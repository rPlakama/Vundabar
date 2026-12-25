# 文献目录（`litelature-dir`）Metadata 实测报告 — Read 扫描摄取 + 外部 Identify

**状态**：基线（修复前）与最终（修复后）两轮完整复跑均已完成；**最终数据见 §0 右列、§10 及文末附录**（§5–§8 保留基线的详细叙述，各节开头给出「最终」摘要）。本报告所有数字均来自 `.nix-state/literature-audit/` 下的机器产物，可逐项复核；post-final 小补丁的定向复扫见 §10.6/§10.11/§10.14，未随补丁全量重跑的项均已标注。
**实测日期**：2026-12-24 22:05 – 23:35（America/Recife，UTC-3；UTC 2026-12-25 01:05 – 02:35），本机 `/home/rplakama/Projects/vundabar`。
**被测二进制（详见 §10.1 映射）**：
* 基线：`server/target/debug/vundabar-server`，`/api/v1/meta` 报告 `git_rev = 4fbd740`（对应 HEAD `db5b863`；`git diff 4fbd740..db5b863 -- server/crates/vundabar-server/src server/crates/vundabar-metadata/src server/migrations_*` 为空）。
* **主 final**：22:39:15 构建的 `server/target/debug/vundabar-server` 冻结快照 `.nix-state/literature-audit/bin/vundabar-server-final`（sha256 `1b54c81f…`；`/api/v1/meta git_rev = d74be96`，即 HEAD `d74be96` + 工作区 metadata 改动）——冷扫 + attach 全量审计（`final/`）。该版本**不含** `LanguageISO` 修复、不含 Bugle Call/GED 的 post-final 修复、不含外部封面 rescan 保留修复。
* postfinal：`bin/vundabar-server-postfinal`（22:47:22，sha256 `4bebe986…`，rev `3268521`）→ Doujinshi-only `LanguageISO` 复扫（`doujinshi-postfinal/`）；`bin/vundabar-server-final2`（22:53:16，`10f22847…`）与 `bin/vundabar-server-final3`（22:57:25，`c84dd00a…`，metadata 声明的 FINAL）→ preserve-check（`preserve-check/`、`preserve-check-final/`）；`bin/vundabar-server-postfix`（见 §10.14）→ Bugle Call / GED addendum 复扫（`bugle-postfix/`、`ged-postfix/`）。
**审计脚本**：`scripts/metadata-audit.mjs` + `scripts/lib/metadata-{common,containers,server,collect,groundtruth,identify,review,preserve,report,summaries,render}.mjs`（零 npm 依赖，Node 24 内置 `fetch` / `node:sqlite` / `zlib`；每个文件 < 800 LOC；复用 `scripts/lib/audit-common.mjs` 的 `HttpClient`/`freePort`/`waitFor`/`sleep`）。`--preserve-check` 为独立的“强制重提取保留”小检查（§10.11）；`--compare` 生成基线→最终对比；`--report-only` 离线重建 summary。
**数据产物**：`.nix-state/literature-audit/{baseline,final,doujinshi-postfinal,preserve-check,preserve-check-final,bugle-postfix,ged-postfix}/` + `bin/` 二进制快照 + `*.log` 运行日志。
**只读声明**：对整个 `litelature-dir` 没有写入、重命名、删除或 chmod；见 §10.12。

---

## 0. 结论速览

| 维度 | 基线（rev 4fbd740） | 最终（rev d74be96 + 工作区；22:39 binary；post-final 补丁见 §10.14） |
| --- | --- | --- |
| 入库 works / series | 1167 / 80 | **1167 / 80** |
| 扫描（冷，最慢库墙钟） | 628.0 s（Mangas；总 1167 files，0 errors） | **994.4 s**（Mangas；总 1167 files，0 errors；含 GED 封面/ComicInfo 新提取 + 同机 IO 争用，非隔离基准，见 §10.2） |
| noisy title（启发式） | 1092 / 1167（93.6%） | 952 / 1167（81.6%；其中 896 次命中为按卷/按章标题，见 §10.4；声明 title 采用 629/629，raw-stem 375） |
| 声明 title 被正确采用（规范化/包含匹配） | 534 / 629 | **629 / 629（100%）** |
| author 覆盖 / 声明匹配 | 420 / 1167（36.0%）· 419 / 690（61%，其中 1 例为韩文作者归一化误判） | **484 / 1167（41.5%）· 467 / 690**（CBZ Writer 255、PDF `/Info` 16、doujinshi 15、EPUB 195/196；GED `Unknown` 222 已过滤） |
| tags 覆盖 / ComicInfo+OPF token 召回 | 59 / 1167 · 134 / 1255（10.7%） | **260 / 1167 · 1255 / 1255（100%）**（distinct 130；含 nhentai 成人标签，声明值行为，见 §10.3/§11） |
| language 覆盖 / 声明匹配 | 428 / 1167 · 427 / 587 | **573 / 1167 · 572 / 587**（主 final 缺 doujinshi `LanguageISO` 15 本；postfinal 修复后 588 / 587/587，见 §10.6） |
| year / overview / cover | 98 / 223 · 22 / 64 · 939 / 1166 | **223 / 223 · 64 / 64 · 1166 / 1166**（GED 222 + 5 本小说补封面；唯一 none = `init.html`） |
| 系列归组（按文件夹分组） | 80 / 80 组正确（标题 = 原始 folder 名） | **80 / 80 组正确**；标题 = 清洗后 folder 名或声明多数派（Aportecaria→The Apothecary Diaries、Konosuba、RE:Zero、Mushoku、Overlord、GED 等 11 组改名；doujinshi `Series=original` 忽略） |
| 自然排序 | 80 系列 0 反序；23 个系列字符串序会错；neighbors 1047 抽查 0 不匹配 | **79 系列 0 反序；The Bugle Call 253 inversions（回归，post-final 修复见 §10.5/§10.14）；23 个系列字符串序会错；neighbors 1047 抽查 0 不匹配** |
| Identify clean 查询：any / top≥0.78 | 32/33 · 30/33（人工：27 个应匹配中 18 correct / 5 wrong / 4 ambiguous） | **30/33 · 26/33**（clean；人工：27 个应匹配中 19 correct / 7 wrong / 1 below-threshold；33 个全样本 20 correct / 9 wrong / 1 below / 3 no-candidate；default 19/27；above 精确率 63%→77%） |
| Identify default（无 q；基线 = 存储标题）：any / top≥0.78 | 32/33 · 22/33（12 个 stored 查询：3 correct / 7 wrong / 2 below-threshold） | **29/33 · 25/33**（default；人工 20 correct / 9 wrong / 4 no-candidate，其中 2 个预期 no-match 为 below）；stored 12：above 3/12 全正确（4 correct / 7 wrong / 1 below；`100` 假接受消失） |
| Apply/queue | 4 次：3 approve（3 标题更新、2 外部封面成功、1 SSRF 拦截）+ 1 reject（work 未变） | 4 次：3 approve（3 标题更新、3 **authors 写入**、2 外部封面成功、1 SSRF 拦截且保留旧封面）+ 1 reject（work 未变）；`metadata_source`/`cover_source=external`/`metadata_json` 合并保留 |
| 只读 guard | 0 写入（冷扫前 marker，冷扫后 / 全部审计后 `find -xdev -newer` 均 0 条） | **0 条**（marker 22:41:37 冷扫前；冷扫后手工 `find -newer` 0；after-scan 0；after-all-phases 0；postfinal/preserve-check 各自 0） |

**一句话**：基线是一个“能扫全、能读、能走通 apply/queue，但元数据几乎全靠文件名/文件夹 fallback”的状态；最终版把**摄取**补齐（声明 title 629/629、author 420→484、tags 59→260 且 token 1255/1255、language 428→573（postfinal 588）、year 98→223、overview 22→64、cover 939→1166、folder/OPF 多数派、ComicInfo/PDF Info/首图封面/Unknown 过滤/LanguageISO）、把 **identify 的假阳性与 above 阈值精确率显著改善**（expected-no-match 假阳性 2→0、above 精确率 63%→77–80%、stored `100` 假接受消失、RanobeDB 恢复、AniList 429 可观测、magic 直查/提示式/ISBN(book) 生效、locks/dismiss/外部封面保留/SSRF 安全通过），但**仍有 5 类真实残留**：① The Bugle Call 排序回归（253 inversions，post-final 已修，见 §10.14）；② GED 的 `EPUB→novel` kind 映射导致 AniList 0 候选（post-final 已加回退，见 §10.14）；③ auto-match 保守策略使 golden-kamuy/the-boxer 判歧义跳过（0/3 matched）；④ OpenLibrary 同名异书并列（Shadow Slave/TBATE/Overlord default）与 AniList 续作包含并列（Mushoku 主 LN 排 5–6）；⑤ AniList 429 与 OpenLibrary 无正解（Release That Witch、Deep Sea Embers）。**top-1 正确率并未“大幅提升”**（expected-match：clean 19/27、default 19/27、oracle 22/27，基线 18/27+4 ambiguous）。详见 §10–§11。

> **诚实声明**：部分作品预期匹配失败是正常的：Doujinshi（nhentai 同人志）、`Capella IF`（pt-BR Re:Zero 同人）、`HighQualitySoftwareEnginnering`（单篇 PDF 文章）、以及 part-BR 译名（`A guerra dos chips` / `Apotecaria`）在公开 provider 中本就没有对应条目或只有英文/不同版本条目；这些不计入“应匹配但失败”。报告中把 `expect = match / uncertain / no_match` 分开统计（§6）。

---

## 1. 环境与只读约束

| 项 | 值 |
| --- | --- |
| 主机 | Linux 7.3.9 x86_64；`nix` (Lix) 2.95.4；`nixpkgs` rev `151fa4e8ddfdd8dd25d945ad94ed54a13de9f6e4`（`flake.lock`） |
| 运行时 | dev shell：Node v24.21.0、Python 3.14.7、`mutool` 1.27.2（mupdf）、`unrar` 7.30（dev shell unrar 包 7.3.1；CBR 用其 `lb`/`p`）；系统 Node v24.22.3 |
| 文献挂载 | `rplakama@moontier:/media/literature` → `/home/rplakama/Projects/litelature-dir`，`fuse.sshfs`（`rw,nosuid,nodev,relatime,user_id=1000,group_id=992`）；只读使用，未写入 |
| 参考库 | `/home/rplakama/Projects/moontier` 未触碰；`Luthesca/` 仅阅读文档（clean-room，未复制代码） |
| 服务器启动 | 临时数据目录 `/tmp/vundabar-lit-baseline/{data,cache,transcode}`；`env.yaml` 0600：`bind_addr 127.0.0.1:<free port>`、`security.secure_cookies:false`、`allow_private_provider_endpoints:true`、`search_index_budget_mib:64`、`hw_transcode:none`、`imperative_libraries:true` + 5 个 `declarative_libraries`（见 §2）；`VUNDABAR_LOG=info` |
| provider 设置 | `PUT /api/v1/admin/settings` 将 6 家全部 `enabled:true`，base_url 保持默认公网 https（未改 mock）；真实外网访问（curl 预检 AniList/MangaDex/MangaUpdates/RanobeDB/OpenLibrary/Hardcover 均可达） |

**只读保护**：扫描前在 literature 之外创建 marker（`readonly-guard.marker`，基线为 `/tmp/vundabar-lit-baseline/guard-marker`，创建于 22:10:25，早于冷扫 22:10:30）；冷扫后、全部审计阶段后各执行一次 `find /home/rplakama/Projects/litelature-dir -xdev -newer <marker> -print`，结果均为 **0 条**。审计脚本本身只调用：`GET` 读接口、`POST /auth/setup|login`、`PUT /admin/settings`（启用 provider）、`POST /admin/scan`、`POST /read/works/{id}/identify/apply`、`POST /admin/metadata/queue/{id}/approve|reject`——全部只改临时 DB，不触碰库目录；`--base-url` 模式下连这些写操作也都落在一次性数据目录里。

---

## 2. 目录清单与库映射

`litelature-dir` 实测 **6060 个文件**（`find -type f | wc -l` 与审计脚本独立 walk 一致；0 个 walk error）：

| 库（name / kind） | root | 文件数 | media（入库候选） | 非媒体 | 实际 works | series |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| Mangas（`manga`） | `mangas/mangas` | 5791 | **945** = cbz 618 · cbr 60 · pdf 45 · epub 222 | 4846 = webp 4483 · jpg 356 · core dump 3 · sh 2 · sqlite 1 · py 1 | 945 | 16 |
| Novels（`novels`） | `novels` | 248 | **204** = epub 203 · html 1 | 44 = jpg 40 · png 3 · py 1 | 204 | 63 |
| Books（`books`） | `books/local` | 2 | **2** = epub 2 | 0 | 2 | 0 |
| Doujinshi（`manga`） | `doujishin` | 15 | **15** = cbz 15 | 0 | 15 | 1（+12 standalone） |
| Articles（`books`） | `articles/HQSE` | 1 | **1** = pdf 1 | 0 | 1 | 0 |
| **合计** | | **6060**（含 root 外 3 个缩略图） | **1167** | 4893（root 内 4890 + root 外 3） | **1167** | **80** |

root 之外：`mangas/thumbnails/{228.jpg,77.jpg,83.webp}`（3 个缩略图，不在任何库 root 内，未入库）。

### 2.1 与任务书 / 先前概况的差异（以实测为准）

* `doujishin` 实际是 **15 个 cbz**：根目录 12 个 + `Sex with Your Otaku Friend is Mindblowing/` 子目录 3 个（不是 13 个平铺）。因 3 个在子目录里，基线把它们归为 1 个 folder 系列；12 个根级 cbz 为 standalone。
* `mangas/mangas/The Greatest Estate Developer (PT-BR)` **不是纯图片目录**：它是 **222 个顶层 `N.epub`（`1.epub`…`222.epub`）+ 222 个 `capitulo-NN/` 图片目录（4483 个 webp）+ `download.py` + 3 个 ~218 MB 的 `core.*` dump**。`N.epub` 是**图片型 EPUB**（每本约 5 MB；`page_N.xhtml` 只含 `<img src="…webp">` 与 `<title>Page #N</title>`；OPF：`title=Capítulo N`、`creator=Unknown`、`language=en`，实际内容是 PT-BR）；它们入库为 222 个 `epub` works。`capitulo-NN/*.webp` 与 core dump/脚本均被 scanner 跳过（未入库）。
* `mangas/mangas/The Bugle Call: Song of War` 除 88 个 cbz 外还有 **5 个 loose 图片目录（356 jpg）**；`novels/RE: Zero` 有 40 张 `-poster.jpg` + 3 png + 1 个 `init.html`；`novels/Sentenced to Be a Hero` 有 1 个 `fix_epub_meta.py`；`mangas/mangas` 还有 `.archive.sqlite3`（86 KB 下载器账本）与 `Golden Kamuy (2014)/sh.sh`、`Vagabond (1998)/sh.sh`。全部被跳过，未产生 works。
* `novels/RE: Zero/init.html` 被当作 reflowable work 入库（标题基线为 `init`，1 章；`<title>Arc 10: The Land of the Lion Kings | Witch Cult Translations</title>`、`lang="en-US"`；是 Witch Cult Translations 的存档页）。因此 Novels = 203 epub + 1 html；`RE: Zero` 系列 = 46 epub + 1 html = 47 works。
* 嵌套目录：`novels/Overlord (LN)…/Novel [EPUB]/`（16 epub）、`novels/Mushoku Tensei…/EPUB/`（26 epub）、`novels/The Beginning After The End/{Arquivo por Volume,Arquivo Unico}/`（14 epub）、`novels/RE: Zero/`、`novels/RE: Zero Ex/`（9 epub）等；均按“root 下第一层目录 = series folder”归组（与预期一致）。

### 2.2 声明式库映射与理由

| 库 | kind | 理由 |
| --- | --- | --- |
| Mangas | `manga` | 漫画 CBZ/CBR/PDF + 混入的 GED EPUB（图片型章节）；series = 首层目录 |
| Novels | `novels` | 轻小说/网文 EPUB + 1 HTML；series = 首层目录（含嵌套子目录） |
| Books | `books` | 2 本独立 EPUB；无 series |
| Doujinshi | `manga` | 同人志 CBZ；3 个在子目录的归 series，根级 12 个 standalone；用 `manga` 以便 identify 走 manga 类 provider |
| Articles | `books` | 1 篇 PDF 文章；无 series；`books` 库以 `kind=book` 参与 identify |

> 说明：`LibraryKind` 只有 `manga|novels|books` 三种 Read 取值，无 `article`；Articles 用 `books` 是映射选择，不是 bug。`ReadWorkKind` 由 scanner 按格式/库派生（实测）：`books` 库 PDF → `comic`；`manga` 库 CBZ/CBR/PDF → `manga`、EPUB → `novel`；`novels` 库 EPUB → `novel`；`books` 库 EPUB → `book`。见 §5.1 的 `by_kind`。
> 库 root 互不重叠；`mangas/mangas` 与 `mangas/thumbnails` 分离（缩略图有意不入库）。

---

## 3. 审计方法与指标定义

### 3.1 两套独立证据

1. **服务器侧（HTTP + 只读 DB）**：`GET /read/libraries`、`/read/libraries/{id}/works`（分页 `sort=title`）、`/read/works/{id}`（detail：`language`/`source_path`/`metadata_source`/`neighbors`/`chapters`）、`/read/series/{id}`（系列顺序）、`/read/libraries/{id}/facets`、`/search?space=read`（`@tag` 与文本）、`/read/works/{id}/pages`、`/pages/0`、`/chapters/0`、`/artwork/work/{id}/cover`、`/admin/scans`、`/admin/overview`、`/admin/activity`、`/admin/metadata/queue`。另用 Node 24 `node:sqlite` **只读**打开 `<data_dir>/library.db` 快照 `read_works`/`read_work_authors`/`read_work_tags`/`read_series`/`metadata_review_queue`（大整数 `fs_size`/`fs_mtime_ns` 在 SQL 里 CAST 为 TEXT，避免 JS 精度异常）。DB 快照在 identify/apply 之前采集（因此 `db.json` 的 queue=0 而 `apply.json` 记录 4 条队列项；apply 后逐 work 用只读 DB 复核 `metadata_json`/`metadata_source`/`tags`）。基线另有 `cold-scan.json`（脚本启动前手动触发的冷扫结果）。
2. **容器 ground truth（独立解析，不经服务器 Rust 代码）**：自写只读 ZIP central-directory 读取（只读 EOCD/central directory + 目标 entry，不整包读 CBZ/EPUB over sshfs）；`unrar lb`（+ `unrar p` 仅在发现 ComicInfo 时）读 CBR；`mutool info` 读 PDF；解析 `ComicInfo.xml`、EPUB `container.xml`→OPF（`dc:title/creator/language/date/description/subject/publisher`、`calibre:series`/`calibre:series_index`、`belongs-to-collection`/`group-position`、`calibre:title_sort`）。共检查 1167 个 media 文件，0 失败（`groundtruth.json`；基线 10.2 s，含 46 个 PDF 的 mutool；CBZ 633 / CBR 60 / PDF 46 / EPUB 427 / HTML 1）。

### 3.2 指标定义（写清楚，避免“匹配率”歧义）

* **声明（declared）**：容器里实际声明的值。标题 = ComicInfo `Title` 或 OPF `dc:title` 或 PDF `/Info Title`；作者 = ComicInfo `Writer`（按逗号拆）或 OPF `dc:creator`；系列 = ComicInfo `Series` 或 OPF `calibre:series`/`belongs-to-collection` 首值；语言 = ComicInfo `Language` 优先，否则 `LanguageISO`，否则 OPF `dc:language`；年份 = ComicInfo `Year` 或 OPF `dc:date` 中 `19xx/20xx`；简介 = ComicInfo `Summary` 或 OPF `dc:description`；tags = ComicInfo `Genre`+`Tags`（按 `,`/`;` 拆，token ≤ 60 字符）或 OPF `dc:subject`。
* ** ingested（服务器产物）**：API card/detail + DB 原始列/关联表；`metadata_json` 里 `source`/`sources`/`comicinfo_fields`/`declared_series`/`series_source`/`series_order` 等键（最终版）也会读取，基线没有这些键（只有 `authors/tags/has_cover` 与 apply 后的 `metadata_source/provider_id/identified_at`）。
* **覆盖（coverage）**：分母为各库 works 数（来自 catalog）；`title/author/language/tags/year/overview/cover` 为“非空/存在”；`cover` = card `cover_url` 存在；`palette` = `palette_seed` 存在。
* **声明→摄取匹配**（启发式，用于定位“丢了什么”，非精确语义等价）：
  * title：`normalizeLoose` 后相等或互相包含；作者：任一声明作者名与存储 author 字符串互相包含（**限制**：归一化只保留 ASCII 字母数字，韩文作者 `흙수저` 被误判为 1 例不匹配，实际值一致）；语言：小写相等或前缀兼容（`en`↔`en-US`）；年份：相等；简介：去掉声明的 HTML 标签后规范化比较前缀/包含；tags：声明 token 与 `read_work_tags` 大小写/规范化比较（`tag token recall = matched / declared`）；系列：声明 Series 与 `series_title` 规范化包含。
* **排序检查**：审计脚本用自己的自然序 tokenizer 只做“检查”，不喂给服务器。`orderMarker` 从 `title` 与 `fs_path` basename 独立解析 `Vol./Volume/vNN`、`Ch./Chapter/Capítulo`、`cNNN`、独立数字；对 `/read/series/{id}` 顺序检查同类 marker 的数值反序（忽略 extra 启发式），并检查 neighbors 相邻一致性与“字符串字典序会不会错”。基线 `Bugle Call` 的 `c003.1: Volume 1 Extras` 等被我的 `VOLUME_RE` 误读为 `volume:1(extra)`、`Trigun` 的 `Ch. 0` 被误标 extra（审计启发式的假阳性；实际顺序正常；最终版仅据实际顺序与人工核对下结论）。
* **noisy title 启发式**（`titleNoise`）：`nhentai_id`、`caps_range`（`[Caps. a-b]`）、`release_tags`（`[English|Digital|Scan|Traduzido|Web Novel Edition|ShadowCam|…]`）、`brackets`、`release_words`（Digital/Web Novel Edition/ShadowCam/…）、`chapter_prefix`（`c001:`）、`chapter_marker_in_title`、`volume_marker_in_title`、`numeric_only_title`、`unofficial_prefix`、`underscore`、`overlong`（>110）、`author_or_publisher_in_title`。这是“可疑"清单，不是“错误率”：比如 `Golden Kamuy - Satoru Noda - Vol. 11` 是合法的 fallback 但确实 noisy。
* **Identify 指标**（样本 33 个，跨库/格式/语言；`IDENTIFY_SAMPLES` 见 `scripts/lib/metadata-identify.mjs`）：
  * `clean` query = 人工给定的清洗标题（如 `Vinland Saga`、`Apotecaria`、`Konosuba`）；`stored` query = 当时 DB 里实际存的标题（仅 12 个样本跑，`storedCap=12`；用于衡量“不改标题直接 identify”的端到端效果）；`default` = 有 stored 结果则用 stored，否则 clean（共 33 个：基线 12 stored + 21 clean）。
  * `any_candidate` = 响应 `candidates.length > 0`；`above_threshold` = top candidate `score >= 0.78`（阈值来自 `vundabar-metadata::matcher::ACCEPT_THRESHOLD`，审计直接采信 API 返回的 score；**审计不重新打分**）；`above_ambiguity` = `top_score >= 0.78` 且 `top_score - runner_up_score >= 0.08`（`AMBIGUITY_MARGIN`，审计按响应候选序计算；注意 runner-up 可能是**另一家 provider 的同名条目**，见 §6.3）。
  * 人工判定（`manual-judgments.json`，45 条：33 clean + 12 stored）基于 top title/provider/id/score 与候选列表人工核对；verdict = `correct / wrong / ambiguous / below_threshold / no_candidate`。“ambiguous” 指标题正确但媒介/条目类型不对或同题多条目无法区分；“below_threshold” 指 top 标题正确/近似但分数 <0.78。
  * 预期分类：`expect = match`（27：manga 15 + novel 12，公开 provider 应有条目；原 16 个 manga 里 Kenki 标 uncertain）、`uncertain`（2：Kenki、Guerra pt-BR 版）、`no_match`（4：Capella 同人、article、2 个 doujinshi）。`CBR` 不含 ComicInfo、`PDF` 无 `/Info` 是已声明的采集事实（§5.2），因此这些格式的 identify 输入只可能是文件名。
* **失败归因**：基线 DTO 无 per-provider 字段；脚本在每次查询前后增量读 server stderr 日志，抓 `metadata provider search failed provider="…" error=…` 行。最终版若响应含 `failed_providers`/`provider_status`，优先用响应字段并同时保留日志归因（见 §10）。

### 3.3 复现命令

```sh
cd /home/rplakama/Projects/vundabar

# 最终（全量冷扫；spawn 自己的临时 server，启 5 个库、6 家 provider、33 样本 + 12 stored + 9 magic + 4 apply）
XDG_CACHE_HOME="$PWD/.nix-cache" XDG_STATE_HOME="$PWD/.nix-state" NIX_CONFIG='eval-cache = false' \
  nix develop .# --command bash -c '
    node scripts/metadata-audit.mjs \
      --server-bin server/target/debug/vundabar-server \
      --output-dir .nix-state/literature-audit/final \
      --compare .nix-state/literature-audit/baseline \
      --literature-dir /home/rplakama/Projects/litelature-dir \
      --run-label final
  '

# 基线 attach 方式（本报告实际使用；冷扫由脚本前的手工触发完成，结果存 cold-scan.json）
node scripts/metadata-audit.mjs \
  --base-url http://127.0.0.1:36699 \
  --server-log /tmp/vundabar-lit-baseline/logs/server.err \
  --guard-marker /tmp/vundabar-lit-baseline/guard-marker \
  --output-dir .nix-state/literature-audit/baseline --run-label baseline

# 只重建 summary.json / summary.md（不连服务器）
node scripts/metadata-audit.mjs --report-only \
  --output-dir .nix-state/literature-audit/final --compare .nix-state/literature-audit/baseline
```

`--server-bin` 模式会在 `/tmp/vundabar-lit-audit-<pid>-<ts>/` 下生成 0600 `env.yaml`、data/cache/transcode、日志，自动选空闲端口，跑完 `SIGTERM` 停服并清理临时目录（`--keep-server`/`--keep-tmp` 可保留）；必须在 `nix develop` 内运行，server 才继承 `mutool`/`unrar`。`--base-url` 模式只连已有 server、不建库（要求 5 个 declarative 库已存在），用于基线/重跑 attach。`--sample N`、`--skip-identify`、`--skip-apply`、`--skip-groundtruth`、`--skip-reader`、`--only-libraries`、`--scan-timeout-ms`（默认 40 min）等见 `--help`。

---

## 4. 扫描结果

### 4.1 冷扫（全新 DB，2026-12-24 22:10:30 触发；`cold-scan.json`）

`POST /api/v1/admin/scan {}` 同时启动 5 个库的后台扫描（每库独立任务，Mangas 与 Novels 并行）；耗时主要受 sshfs 读 + 逐 work 封面/页面提取影响。

| 库 | 墙钟 | files_total | created | updated | skipped | errors | 备注 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mangas | **628.0 s** | 945 | 945 | 0 | 0 | 0 | 618 cbz + 60 cbr（unrar）+ 45 pdf（mutool 渲染 page 0）+ 222 图片型 EPUB；封面 723（GED 222 无封面） |
| Novels | **416.9 s** | 204 | 204 | 0 | 0 | 0 | 203 epub + 1 html；chapter_cache 65k 行、epub_resources 图片/字体落 media.db |
| Doujinshi | 10.0 s | 15 | 15 | 0 | 0 | 0 | 15 个 nhentai cbz（ComicInfo 存在但基线未解析） |
| Books | 1.1 s | 2 | 2 | 0 | 0 | 0 | 2 epub（OPF 元数据） |
| Articles | 0.3 s | 1 | 1 | 0 | 0 | 0 | 1 pdf，mutool 渲染 84 页封面 |
| **合计** | **628.0 s**（总墙钟 ~10.5 min） | **1167** | **1167** | 0 | 0 | **0** | 全部入库；无 unreadable、无跳过错误 |

* 扫描期间**没有** unreadable file / 提取失败告警；整个 server 日志 82 行、81 WARN / 0 ERROR：其中 80 条是 identify 阶段的 provider 失败（ranobedb 404 ×40、hardcover 400 ×40，见 §6.2），1 条是冷扫 Novels 期间 `slow statement`（`INSERT OR REPLACE INTO chapter_cache` 1.8 s）。
* 扫描并发：5 个库同时进入 discovering/persisting（Mangas 与 Novels 重叠），因此“总墙钟 ≈ max(库耗时)”而不是求和；任务书里“read scanner 顺序执行”在本版本不成立（库间并发、库内逐文件串行）。
* catalog 数量：1167 works、80 series（详见 §5.1、§5.7）；`/admin/overview`：`read_libraries:5, read_works:1167`。

### 4.2 热重扫（同 DB；脚本 attach 运行 `scan.json`；两次热扫 12.1 s / 4.5 s）

| 库 | 墙钟 | files_total | created | updated | skipped | errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Articles | 0.1 s | 1 | 0 | 0 | 1 | 0 |
| Books | 0.1 s | 2 | 0 | 0 | 2 | 0 |
| Doujinshi | 0.1 s | 15 | 0 | 0 | 15 | 0 |
| Novels | 0.8 s | 204 | 0 | 0 | 204 | 0 |
| Mangas | 3.2 s | 945 | 0 | 0 | 945 | 0 |

热扫只做 discovery + stat-gate 比较，全部 `skipped`（0 重建、0 更新、0 errors）；第一次热扫 12.1 s（发现阶段遍历 5791 个 sshfs 目录项），第二次 4.5 s。`scan.json` 的 `wall_ms=4522`。

### 4.3 存储与 DB 规模（旁证，非 metadata 功能）

| 项 | 值 |
| --- | --- |
| 源目录 | Mangas 29 GB · Novels 3.1 GB · Doujinshi 157 MB · Books 1.8 MB · Articles 2.8 MB（`du -sh`，sshfs）≈ **32.2 GB** |
| data dir（冷扫后） | **5.06 GB**：`media.db` 4.94 GB（+ WAL 105 MB）、`library.db` 5.8 MB（+ WAL 4.3 MB） |
| `media.db` 构成 | `epub_resources` 9,467 行 / **4.15 GB**（主要是 222 个 GED 图片 EPUB 的 webp 图片整包复制入库）；`chapter_cache` 65,013 行 / 693 MB；`archive_entries` 56,449 行；`page_cache` 0；`artwork_cache` 1,018（939 work + 79 series 封面） |
| cache dir | 590 MB（`cache/artwork/...` 封面图与 palette） |
| DB 计数（apply 前快照） | `read_works` 1167 · `read_series` 80 · `read_authors` 62 · `read_tags` 22 · `read_work_tags` 135 · `read_work_authors` 457 · `read_chapters` 65,013 · `metadata_review_queue` 0 |

> 观察（非本任务验收项）：`epub_resources` 把 EPUB 内图片/字体全量复制进 `media.db`，使 5.8 GB 的 Mangas 源（其中 2.8 GB 是 GED EPUB）膨胀出 4.15 GB 资源表；这不是 metadata 问题，但值得 operator 知道（§12）。

---

## 5. 摄取元数据质量（基线）

> **最终（§10.3–§10.6）**：以下 §5 是**基线**的逐项数据与叙述（保留用于对比）。最终版：声明 title 629/629、author 484/1167（467/690）、tags 260 works / 1255 tokens、language 573（postfinal 588）/ 572（postfinal 587）、year 223、overview 64、cover 1166/1166、GED 222 封面（webp）/`Capítulo N`/`Unknown` 过滤、doujinshi `Series=original` 忽略、folder 清洗与多数派改名、ComicInfo/PDF `/Info`/`LanguageISO`（postfinal）；详见 §10.3/§10.4。

### 5.1 覆盖率总表（`catalog.json` + `db.json`；分母 = works）

| 库 | works | title 非空 | author | language | tags | year | overview | cover | series | palette |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Articles | 1 | 1 (100%) | 0 | 0 | 0 | 0 | 0 | 1 (100%) | 0 | 1 |
| Books | 2 | 2 (100%) | 2 (100%) | 2 (100%) | 2 (100%) | 2 (100%) | 2 (100%) | 2 (100%) | 0 | 2 |
| Doujinshi | 15 | 15 (100%) | 0 | 0 | 0 | 0 | 0 | 15 (100%) | 3 (20%) | 15 |
| Mangas | 945 | 945 (100%) | 222 (23.5%) | 222 (23.5%) | 0 | 0 | 0 | 723 (76.5%) | 945 (100%) | 723 |
| Novels | 204 | 204 (100%) | 196 (96.1%) | 204 (100%) | 57 (27.9%) | 96 (47.1%) | 20 (9.8%) | 198 (97.1%) | 204 (100%) | 198 |
| **合计** | **1167** | **1167 (100%)** | **420 (36.0%)** | **428 (36.7%)** | **59 (5.1%)** | **98 (8.4%)** | **22 (1.9%)** | **939 (80.5%)** | **1152 (98.7%)** | **939** |

> 所有 works 的 title 都非空，但 **1166 / 1167 的 title 就是文件 stem**（唯一例外 `Guerra_dos_Chips.epub`：Standalone 根文件走了 OPF title `A guerra dos chips: …`）；Mangas 945/945、Novels 204/204、Doujinshi 15/15、Articles 1/1 的 `title_is_stem = true`。即“title 100%”只是“有字可显示”，不是“元数据正确”。

`by_kind`/`by_format`（`catalog.json → by_library`，实测）：Mangas = cbz 618 / cbr 60 / pdf 45 / epub 222 → **kind = manga 723（cbz/cbr/pdf） + novel 222（epub，即 GED）**；Novels = epub 203 + html 1 → novel 204；Books = epub 2 → book 2；Doujinshi = cbz 15 → manga 15；Articles = pdf 1 → **comic 1**。这一映射（`manga` 库的 EPUB → `novel`，`books` 库的 PDF → `comic`）是 §10.7/§10.14 中 GED identify 被 kind 过滤、文章按 comic provider 查询的直接原因。

### 5.2 各容器“声明了什么” vs “摄取到了什么”（`groundtruth.json`）

**容器声明总量（1167 个 media 文件）**：

| 容器 | 文件 | 声明情况（独立解析） |
| --- | ---: | --- |
| CBZ | 633 | **ComicInfo 270 / 633（42.7%）**：255 manga（Golden Kamuy 31、Vagabond 37、Tokyo Ghoul 145、Kenki 19、Trigun 23）+ 15 doujinshi；其余 348 无 ComicInfo（The Boxer 133、Centuria 110、Blood on the Tracks 17、Hells Paradise 13、The Bugle Call 88? 实为 88 无 CI、JoJolion 2 个 cbz 等）。字段频次：`Series` 270、`Writer` 270、`Number` 255、`Manga` 228、`Count` 213、`Title` 202、`Genre` 187、`Penciller` 164、`Inker/CoverArtist/Publisher/Language` 各 145、`Year` 125、`Volume` 68、`Web` 57、`Translator` 56、`Summary` 42、`Tags/LanguageISO/PageCount/AgeRating/Format` 各 15、`AlternateSeries` 13、`Characters` 11、`Day/Month` 57。 |
| CBR | 60 | **0 / 60 有 ComicInfo**（Trigun Maximum 11、JoJo Part 7 24、JoJolion 25）；无任何内嵌元数据；`unrar lb` 全部可读、共 9,874 页图。 |
| PDF | 46 | **0 / 46 有 `/Info` Title/Author/Subject/…**（`mutool info` 全部无 Info 字段）；只有页数（45 个 manga 卷：Vinland 29 + Mob Psycho 16；1 文章 84 页）。PDF 元数据只能靠文件名/文件夹；封面由 page 0 渲染。 |
| EPUB | 427（222 GED + 203 novels + 2 books） | `dc:title` 427、`dc:creator` 420、`dc:language` 427、`dc:date` 115、`dc:publisher` 83、`dc:subject` 59（共 57+2 works）、`dc:description` 22；`calibre:series` 61、`calibre:series_index` 61、`belongs-to-collection` 30、`group-position` 30 → **series 声明 89 个 works**（11 个 folder 组；Konosuba、RE: Zero、RE: Zero Ex、Mushoku、Aportecaria 等）；`publisher` 只出现在 Konosuba(15)、Yen Press 系、RE: Zero 等（83）。 |
| HTML | 1 | `<title>Arc 10: The Land of the Lion Kings \| Witch Cult Translations</title>`、`lang="en-US"`（基线未用 title，用了 stem `init`；language 从 html lang 得到 `en-US`）。 |

**声明 → 摄取对比（按来源）**：

| 来源 | 声明 works | 基线摄取 | 结论 |
| --- | ---: | --- | --- |
| ComicInfo 标题 `Title` | 202（Tokyo Ghoul 145、Kenki 19、Trigun 23、doujinshi 15） | 0 个用于 title（全部拼进/丢弃，title=stem） | **缺口**；但 `title_matches_declared` 里 187 个“匹配”是 stem 恰好包含 ComicInfo Title（如 stem `Tokyo Ghoul - Capítulo 10 [ShadowCam]` 包含 `Capítulo 10`），并非真正采用了声明值 |
| ComicInfo `Series` | 270 | 0（series 用 folder） | **缺口**；folder 分组本身 80/80 正确，但系列标题是原始 folder 名（§5.7） |
| ComicInfo `Writer` | 270 | 0（author 为空） | **缺口** |
| ComicInfo `Genre`/`Tags` | 187 / 15 | 0 | **缺口**；`@Horror` 等搜索 0 命中 |
| ComicInfo `Language`/`LanguageISO` | 145 (`es`) / 15 (`en`) | 0 | **缺口**；Doujinshi 15 个 `en` 丢；Tokyo Ghoul 145 个 `es` 丢 |
| ComicInfo `Year` | 125 | 0 | **缺口** |
| ComicInfo `Summary` | 42 | 0 | **缺口** |
| ComicInfo `Publisher` | 145 | 0 | **缺口** |
| CBZ/CBR/PDF `Author`/`Title` 等 | CBR/PDF 0 | 0 | 符合声明（无数据）；PDF Title 只能 fallback |
| EPUB `dc:title` | 427 | 采用 0（除 `Guerra_dos_Chips.epub` 根文件外全部 stem） | **缺口**；`title_matches_declared` 中 113/203 是 stem 恰好等于/包含 OPF title（如 `Lord of Mysteries.epub` stem = OPF title） |
| EPUB `dc:creator` | 420 | **420/420 写入 author**（419 匹配，1 例韩文归一化误判） | **符合**（`author` 字段、`read_authors` 62 行；多作者 25 works 如 `Natsume Akatsuki and Kurone Mishima, Kurone Mishima`） |
| EPUB `dc:language` | 427 | **427/427** + HTML 1 (`en-US`) = 428 | **符合** |
| EPUB `dc:date` | 115（其中 17 个为 `0101-01-01…` 伪日期 → 可解析年份 98） | **98/98 匹配**（Novels 96 + Books 2） | **符合**（伪日期不产 year，正确） |
| EPUB `dc:description` | 22 | **22/22** 写入 overview（清洗掉 HTML；人工/自动比较 22/22 内容一致） | **符合** |
| EPUB `dc:subject` | 59（57 novels + 2 books，130 个 token） | **57/57 works 全部写入**（134 token 匹配 / 1255 总 token） | **符合**（OPF 部分）；ComicInfo 部分全丢 |
| EPUB `series`（calibre/collection） | 89（11 folder 组） | 0 用于 series 标题（用 folder） | **缺口**（但 folder 分组 80/80 正确） |
| PDF `/Info`、CBR ComicInfo | 0 / 0 | — | 无声明可摄 |

**结论**：基线的“元数据”实质 = **EPUB OPF 的 creator/language/date/description/subject + 文件 stem 标题 + folder 系列 + 首图/首卷封面**；CBZ/CBR/PDF 全部 0 元数据；ComicInfo 270 个文件（含 15 个有完整 Title/Series/Writer/Genre/Tags/Language/Year/Tags 的 doujinshi 与 145 个 Tokyo Ghoul）完全没被读取。

### 5.3 标题质量（noisy 检测 + 20 个可疑样例）

* 启发式命中：**1092 / 1167（93.6%）**；按库：Mangas 926/945（98.0%）、Novels 151/204（74.0%）、Doujinshi 15/15（100%）、Books 0/2、Articles 0/1。原因计数（可叠加）：`volume_marker_in_title` 368、`release_words` 346、`brackets` 275、`chapter_marker_in_title` 263、`numeric_only_title` 222（GED 的 `1`…`222`）、`release_tags` 156、`underscore` 89、`caps_range` 88、`author_or_publisher_in_title` 80、`chapter_prefix` 69、`unofficial_prefix` 42、`nhentai_id` 15、`overlong` 5。
* 20 个可疑样例（基线；完整 24 条见 `summary.md` / `summary.json → titles.examples`；含声明值对照）：

| # | 库 | 存储 title（基线） | 文件 / 声明 | 可疑原因 |
| ---: | --- | --- | --- | --- |
| 1 | Mangas | `Tokyo Ghoul - Capítulo 1 [ShadowCam]` | ComicInfo Title=`Capítulo 1`, Series=`Tokyo Ghoul` | release_tags, brackets, chapter_marker |
| 2 | Novels | `KonoSuba - Volume 01 [Yen Press][Kobo]` | OPF title=`Konosuba: God's Blessing on This Wonderful World!, Vol. 1` | brackets, volume_marker, publisher_in_title |
| 3 | Novels | `Mushoku Tensei_ Jobless Reincarnation Vol. 1 - Rifujin na Magonote` | OPF title（`Mushoku Tensei: Jobless Reincarnation (LN) …` 类） | volume_marker, underscore, author_in_title |
| 4 | Mangas | `Vol. 01 [Caps. 001-010]` | Vagabond ComicInfo Series/Volume/Writer；无 Title | caps_range, brackets, volume_marker |
| 5 | Mangas | `c017: Chapter 17 - Volume 6 (Rillant) {f}` | Bugle Call 无 ComicInfo | chapter_prefix, chapter/volume_marker, brackets |
| 6 | Mangas | `c019.1: Vol. 1` | Bugle Call extras | chapter_prefix, volume_marker |
| 7 | Mangas | `100`（GED 222 个 `1`…`222`） | OPF title=`Capítulo 100`、creator=`Unknown`、language=`en` | numeric_only_title（222 个；`100` 在 identify 里精确命中无关漫画，§6.4） |
| 8 | Doujinshi | `nhentai-234744 - (FF31) [Aoinhatsu (Aoin)] A29S2B (NieR-Automata) [English] {Hennojin}` | ComicInfo Title=`(FF31) [Aoinhatsu (Aoin)] A29S2B (NieR:Automata) [English] {Hennojin}`、Series=`nier automata`、Writer=`aoin`、LanguageISO=`en`、Tags=…、Year=2018 | nhentai_id, release_tags, brackets, release_words |
| 9 | Mangas | `Golden Kamuy - Satoru Noda - Vol. 11` | ComicInfo Series=`Golden Kamuy`、Volume=11、Writer=`Satoru Noda` | volume_marker, author_in_title（fallback 可接受，但声明值未用） |
| 10 | Mangas | `JoJolion - Vol. 20 [Caps. 079 - 082]` | CBR 无 ComicInfo | caps_range, brackets, volume_marker |
| 11 | Mangas | `The Boxer 001 (2020) (Digital) (YameteOnii-sama)` | CBZ 无 ComicInfo | release_words, release_tags, brackets |
| 12 | Mangas | `c001: Dreams of Sound` | Bugle Call 无 ComicInfo | chapter_prefix |
| 13 | Novels | `Sentenced to Be a Hero - Volume 07 [Yen Press][Kobo]` | OPF title 可用 | brackets, volume_marker, author/publisher_in_title |
| 14 | Novels | `ReZero - v01 (Web Novel Edition)` | OPF title=`Re:Zero: Volume 1 (Web Novel Edition)` | volume_marker（v01）, brackets/release_words |
| 15 | Novels | `Apotecaria Vol 1 Novel` | OPF title=`The Apothecary Diaries: Volume 1`；folder `Aportecaria` | volume_marker + 与声明 title/系列名不一致 |
| 16 | Novels | `The Beginning After The End - Volume 10` | OPF title 可用 | volume_marker（相对温和） |
| 17 | Novels | `Re:Zero: Volume 1 (Web Novel Edition)`（若取 OPF） | 同上 | —（op 参考） |
| 18 | Doujinshi | `nhentai-448244 - [Aoin] The Escort and the Flower Girl (Final Fantasy 7) [English]` | ComicInfo Title 有；Series=`final fantasy vii` | nhentai_id, release_tags, brackets |
| 19 | Novels | `ReZero - v44 (Web Novel Edition)` / `v45` / `v46` | 无封面；OPF title `Re:Zero: Volume 44…` | volume_marker, release_words |
| 20 | Novels | `init` | `RE: Zero/init.html`；`<title>Arc 10: The Land of the Lion Kings \| Witch Cult Translations</title>` | 文件名 fallback；1 个 work 的标题明显不可读 |

> `title_matches_declared = 534/629` 这个数字要谨慎解读：其中 CBZ 187 个是 stem 包含 ComicInfo `Title`（`Capítulo N` 在 `Tokyo Ghoul - Capítulo N [ShadowCam]` 里），GED 222 个是 stem `N` 与 OPF `Capítulo N` 的“数字包含”勉强算匹配（`my` 匹配逻辑 `normalizeLoose('100')` vs `capitulo 100` → `b.includes(a)`? 实际 `100` 与 `capitulo 100`：a="100", b="capitulo 100" → b.includes(a)=true → 记 match；并非采用）；Novels 113 个是 stem 恰好等于 OPF title（如单本 web novel）。**真正“采用声明 title”的只有 1 个（Guerra）**。

### 5.4 作者

* 覆盖 420 / 1167（36.0%）：全部来自 EPUB `dc:creator`（Novels 196 + Books 2 + GED 222）。CBZ `Writer` 270（255 manga + 15 doujinshi）**全丢**；Doujinshi 0/15；Articles 0/1。
* 去重：`author` 字符串 62 种；`read_authors` 62 行；`read_work_authors` 457 行；多作者 works 25（如 `Natsume Akatsuki and Kurone Mishima, Kurone Mishima`、`Shinichirou Otsuka, Brant, Tappei Nagatsuki`、`Tappei Nagatsuki` ×35 等）。
* **质量**：GED `creator=Unknown` 使 `Unknown` 成为 top author（×222）——声明值即 `Unknown`，属声明噪声而非解析错误；建议按“无作者”处理（见 §11）。
* 未匹配 1 例：`Regressor Instruction Manual` 的韩文作者 `흙수저`（存储与声明一致；审计的 `normalizeLoose` 只保留 ASCII 导致误判，非服务器问题）。
* 声明→摄取匹配 419 / 690：CBZ 270 个声明 author 全丢（0/270），EPUB 419/420。

### 5.5 Tags 与 `@tag` 搜索

* 基线覆盖：**59 / 1167 works（5.1%）**、135 行 `read_work_tags`、22 个 distinct tags（其中 21 个来自 OPF subjects：`Light Novel` 27、`Fantasia Sombria` 17、`Enterbrain` 16、`ReZero` 13、`RZ` 13、`WN` 13、`Fantasy` 6、`Fiction` 6、`Arc 5` 5、`Arc 6` 5、`Arc 9` 2、`Re:Zero` 2、`Fanfiction` 1、`Re:Zero`/`Romance`、`Guerra` 的 400+ 字长 subject 1 个等）。
* 声明 token：ComicInfo `Genre`+`Tags` 产生 920 tokens（187 个 manga + 15 doujinshi），OPF subjects 130 个 token（其中 1 个 400+ 字符长串）；总 1255 次 / 130 个不同 token；**召回 134 / 1255（10.7%）**——全部来自 OPF。
* 缺失的声明 tag（按涉及 works 数）：`drama` 187、`supernatural` 164、`horror` 145、`seinen` 145、`manga` 42、`action` 42、`adventure` 42、`comedy` 23、`sci-fi` 23、`shounen` 23、`space` 23、`super power` 23、`full color` 12、`big breasts` 10…
* `GET /api/v1/search?space=read&q=@tag`（nucleo 模式）实测：

| 探针 | 声明涉及 works | 基线搜索 total | 说明 |
| --- | ---: | ---: | --- |
| `@"Light Novel"` | 27（OPF） | 20（limit=20 截断） | OPF subject 生效（`matched_tags` 命中） |
| `@"Fantasia Sombria"` / `@Enterbrain` / `@ReZero` / `@RZ` / `@WN` | 17 / 16 / 13 / 13 / 13 | 17 / 16 / 13 / 13 / 13 | OPF subject 生效 |
| `@Fantasy` | 25（OPF 6 + ComicInfo 19?） | 6 | 仅 OPF |
| `@Romance` | 20 | 1 | 仅 OPF（Guerra 长串/`Capella`）；ComicInfo 无 Romance 单独项，实际 OPF Romance 包含在 subject 中？ |
| `@Horror` / `@Seinen` / `@Action` / `@Manga` / `@Supernatural` | 145 / 145 / 42 / 42 / 164（ComicInfo） | **0 / 0 / 0 / 0 / 0** | ComicInfo Genre/Tags 未入库 → 搜索/facets 全空 |
| 文本搜索 `Vinland Saga` / `Golden Kamuy` / `Konosuba` / `Lord of Mysteries` / `The Greatest Estate Developer` / `HighQualitySoftwareEnginnering` | — | 均命中（见 `catalog.json → search.text`） | FTS/nucleo 标题检索正常 |

* facets（`/read/libraries/{id}/facets`）：基线 `tags` 只有 Novels/Books 非空（来自 OPF）；Mangas/Doujinshi/Articles `tags: []`；`authors` 仅 Novels/Books 有值。修复后应反映 ComicInfo Genre/Tags 与 CBZ Writer。

### 5.6 语言

* 存储分布（428 非空）：`en` 297、`pt-BR` 74、`pt` 30、`en-US` 27；缺失 739。
* 声明分布（587 非空）：`en` 312、`es` 145、`pt-BR` 74、`pt` 30、`en-US` 26；缺失 580。
* 精确对账：EPUB 427（203 novels + 2 books + 222 GED）+ HTML 1（`en-US`）= 428 全部写入；缺失的 160 = Tokyo Ghoul `es` 145 + Doujinshi `en` 15（ComicInfo Language/LanguageISO 未读）。`en-US` 存储 27 vs 声明 26 的 +1 正是 `init.html` 的 `<html lang="en-US">`。
* 声明与内容不一致的已知情形：GED 222 个 OPF `language=en`，但正文是 PT-BR 图片章节（声明值如此，基线照抄；不要求猜语言，报告如实记录）。

### 5.7 系列归组、系列标题、排序

**归组**（`series.json` / `summary.json → series`）：
* folder 派生组 **80 / 80 正确**：Mangas 16 组（`The Greatest Estate Developer (PT-BR)` 222、`Tokyo Ghoul` 145、`The Boxer (Digital) (YameteOnii-sama)` 133、`Centuria` 110、`The Bugle Call: Song of War` 88、`Vagabond (1998)` 37、`Golden Kamuy (2014)` 31、`Vinland Saga (2005)` 29、`JoJo … Part 8_ JoJolion` 27、`JoJo … Part 7 Steel Ball Run` 24、`Trigun` 23、`Kenki Renka_ Re:Zero…` 19、`Blood on the Tracks (2020-2024) (Digital) (LuCaZ)` 17、`Mob Psycho 100` 16、`Hells Paradise` 13、`Trigun Maximum` 11；Mangas 16 个 folder 组、16 个 series 行）；Novels 63 组（最大 `RE: Zero` 47、`Mushoku…` 26、`Overlord…` 16、`Konosuba` 15、`Aportecaria` 14、`The Beginning After The End` 14、`RE: Zero Ex` 9、`Sentenced to Be a Hero` 8，其余多为 55 个单本 series）；Doujinshi 1 组（`Sex with Your Otaku Friend is Mindblowing` 3；12 个根级 cbz standalone）；Books/Articles 0 组（2+1 standalone）。
* `works_with_series` 1152 / 1167；standalone 15（12 doujinshi + 2 books + 1 article）；`empty_series` 0；`orphan` 0；重复标题组 0。
* **系列标题 = 原始 folder 名（80/80 `title_equals_folder`）**：`Golden Kamuy (2014)`、`Vagabond (1998)`、`Vinland Saga (2005)`、`Blood on the Tracks (2020-2024) (Digital) (LuCaZ)`、`JoJo no Kimyou na Bouken Part 8_ JoJolion`、`Kenki Renka_ Re:Zero kara Hajimeru Isekai Seikatsu † Shinmeitan`、`The Greatest Estate Developer (PT-BR)`、`The Boxer (Digital) (YameteOnii-sama)`、`Mushoku Tensei_ Jobless Reincarnation (LN) - [Completo] _ Traduzido por Tsundoku Traduções`、`Overlord (LN) - [Completo] _ Traduzido por PH`、`Aportecaria`、`RE: Zero`、`The Beginning After The End` 等——即 folder 里的发布组/译者/年份/别名后缀没有清洗。
* 声明 series 落入 folder 的 11 组（`folder_groups_with_declared=11`）：9 组与 folder 标题“包含匹配”（Konosuba、Mushoku、RE: Zero、RE: Zero Ex、Golden Kamuy、Vagabond、Tokyo Ghoul、Trigun、Kenki）；**2 组不同**：
  * `Aportecaria`：14/14 声明 `The Apothecary Diaries`（Luthesca 期望的“多数声明胜出”→ 应改为 `The Apothecary Diaries`）；
  * `Sex with Your Otaku Friend is Mindblowing`：3/3 声明 `original`（**不是系列名**，是 nhentai fandom 字段；不应采用，见 §11）。
* 根级 doujinshi 的 ComicInfo `Series` 值：`nier automata`×2、`demons souls`×2、`sekiro shadows die twice`、`fate grand order`、`violet evergarden`、`bloodborne`、`original`、`hololive`、`final fantasy vii`、`elden ring`——都是 fandom/parody，不是作品系列；基线未用它们（正确）；若最终按 declared series 建组需避免把它们变成 12 个 1-work 系列。

**排序**（`summary.json → ordering`）：
* `/read/series/{id}` 顺序：80 个系列 **0 个数值反序**；**23 个系列若按字符串字典序会错**（`Vol. 02` vs `Vol. 10`、`Capítulo 10` vs `Capítulo 100`、`c002` vs `c010`、`1` vs `10`、`Vol. 81` vs `Vol. 100` 等）——自然序全部正确。
* 抽查（顺序：首 3 个 → 末 3 个；marker 为审计独立解析）：

| 系列 | works | 首 3 个 | 末 2 个 | 反序 | 字符串序会错 | neighbors 检查 |
| --- | ---: | --- | --- | ---: | --- | --- |
| Golden Kamuy | 31 | Vol. 1, Vol. 2, Vol. 3 | Vol. 30, Vol. 31 | 0 | 是 | 29/0 |
| Vagabond | 37 | Vol. 01, Vol. 02, Vol. 03 | Vol. 36, Vol. 37 | 0 | 是 | 35/0 |
| Tokyo Ghoul | 145 | Capítulo 1, Capítulo 1.5, Capítulo 2 | Capítulo 144, Capítulo 145?（按 marker 1..145） | 0 | 是 | 143/0 |
| Vinland Saga | 29 | Vol.01…Vol.03 | Vol. 29? | 0 | 是 | 27/0 |
| The Boxer | 133 | 001, 002, 003 | 131, 132, 133? | 0 | 是 | 131/0 |
| The Bugle Call | 88 | c001, c002, c003 | c046?（含 c003.1/c038.1/… Extras 在系列末尾） | 0 | 是 | 86/0 |
| The Greatest Estate Developer | 222 | 1, 2, 3 | 221, 222 | 0 | 是 | 220/0 |
| JoJo Part 7 | 24 | Vol. 81, 82, 83 | Vol. 100, 101, 102 | 0 | 是 | 22/0 |
| JoJolion | 27 | Vol. 1…Vol. 3 | Vol. 26, 27 | 0 | 是 | 25/0 |
| Mob Psycho 100 | 16 | Vol 01…03 | … | 0 | 是 | 14/0 |
| Konosuba | 15 | Vol. 1…3 | … | 0 | 是 | 13/0 |
| Mushoku Tensei | 26 | Vol. 1…3 | … | 0 | 是 | 24/0 |
| RE: Zero | 47 | `init`(none), v01, v02 | v45, v46? | 0 | 是 | 45/0 |
| RE: Zero Ex | 9 | `init`? no；number:10? + v01.. | … | 0 | 是 | 7/0 |
| TBATE | 14 | `Arquivo Unico`(none), Vol. 1..3 | … | 0 | 是 | 12/0 |
| Overlord | 16 | Vol. 1…3 | … | 0 | 是 | 14/0 |
| Aportecaria | 14 | Vol. 1…3 | … | 0 | 是 | 12/0 |

（完整 80 行见 `summary.json → ordering.per_series`；上表末列部分值以该文件为准。）
* neighbors：1047 个系列内相邻 work 检查，**0 不匹配**（`/read/works/{id}/neighbors` 的 prev/next 与 `/read/series/{id}` 顺序一致）。
* extras：3 个系列有 extra 标记（`The Bugle Call` 的 `c003.1: Volume 1 Extras` 等、`Kenki` 的 `unofficial_Ch. 1.1`?、`Trigun` 的 Ch.0 被审计启发式误标；**实际** `Bugle Call` 的 Extras 在系列末尾，`Trigun` Ch.0 在首位——人工核对；基线顺序本身无误）。
* 库级 `sort=title`（`/read/libraries/{id}/works?sort=title`）按 title 的自然序全局排序，因此跨系列同名/同前缀会交错：5/80 个系列在库列表中不连续（`RE: Zero`/`RE: Zero Ex`、`Trigun`/`Trigun Maximum`、`Kenki`、`Sex…` 与其它 nhentai 标题交错）；这是 title 排序的预期，不是归组错误；系列内顺序/neighbors 走 series 路由正确。

### 5.8 封面与 reader 可用性

**封面**：939 / 1166 应有封面（`expected_cover` 按 canonical 规则：CBZ/CBR 有页图、PDF 有页、EPUB 视作应有）= 80.5%；palette 939（每个封面都有 palette）。缺失 227：
* **GED 222 个图片型 EPUB**：无 embedded cover、无 sibling `cover.*`/`folder.*` → 无封面（但每个 EPUB 内有 `page_N.xhtml` 图片与 `capitulo-NN/*.webp` 目录可作 fallback 候选）；
* **5 个 novels**：`Re_Zero − Starting Life in Another World`、`ReZero - v44`、`v45`、`v46`、`Tsugihagu`（`RE: Zero` 的 40 张 `-poster.jpg` 只覆盖部分 vNN；v44–46 无 poster）。
* 其余作品均有封面（CBZ 首图 618? 除 GED 外 618 cbz 中 618 有封面；CBR 60；PDF 46；EPUB 2 + 198 novels = 200；合计 618+60+46+200+15=939；与表一致）。
* 系列封面：79 个 series 有封面（80 个系列中 `Sex…`? 或某单本系列无？`artwork_cache` 1018 = 939 work + 79 series；`series` 里 1 个无封面）。

**reader 抽查（13 个探针，覆盖 5 库 × {cbz, cbr, pdf, epub, html}；`reader.json`）**：

| 探针 | work | `/pages` manifest | 首内容 | 封面 | 备注 |
| --- | --- | --- | --- | --- | --- |
| manga cbz（Golden Kamuy Vol. 11） | #? `Golden Kamuy - Satoru Noda - Vol. 11` | 200，190 页 | `/pages/0` 200 · 636,508 B jpeg | 200 jpeg | page0 == cover；随机访问 OK |
| manga cbz（Tokyo Ghoul Cap. 10，es） | #? | 200，37 页 | `/pages/0` 200 · 573,242 B jpeg | 200 jpeg | — |
| manga cbr（Trigun Maximum Vol.01） | #? | 200，192 页 | `/pages/0` 200 · 263,271 B jpeg | 200 jpeg | unrar 实际可用（`unrar` 在 PATH） |
| manga cbr（JoJo Part 7 Vol. 100） | #? | 200，153 页 | `/pages/0` 200 · 958,953 B jpeg | 200 jpeg | — |
| manga pdf（Vinland Saga Vol.01） | #? | 200，216 页 | `/pages/0` 200 · 1,252,962 B png | 200 png | mutool 渲染 page 0；封面即渲染图 |
| manga epub（GED `100.epub`） | #702 | 200，22 章（reflowable） | `chapters/1` 200，图片 `<img src="…/resources/1%20-%20002.webp">`（html 128 B，word_count 0） | **无**（card `cover_url` null） | 图片型 EPUB：word_count=0、标题 `Page #N`；资源 URL 已重写，`/resources/` 可读（见 §12 备注） |
| novel epub（Konosuba Vol.01） | #86 | 200，41 章 | `chapters/21` 200 · 51,309 B（word=4,285? 见 reader.json） | 200 · 1,405,002 B jpeg | 第 0 章是 `Cover` 空章，内容章正常 |
| novel epub（Lord of Mysteries） | #? | 200，1,438 章 | `chapters/0` 200 · 257,054 B | 200 · 2,421,248 B png | 单本 web novel，章节切分正常 |
| novel html（RE: Zero `init.html`） | #431 | 200，1 章 | `chapters/0` 200 · 14,135 B | **无** | 存档页作为 1 个 work；标题 `init` noisy；内容可读（HTML 清理后） |
| doujinshi cbz（nhentai-234744） | #? | 200，23 页 | `/pages/0` 200 · 298,225 B jpeg | 200 jpeg | — |
| book epub（Guerra_dos_Chips） | #4 | 200，75 章 | `chapters/71` 200 · 139,332 B（最大词数章） | 200 · 123,072 B jpeg | 0 章是 Cover 空章 |
| book epub（Capella IF） | #2 | 200，14 章 | `chapters/9` 200 · 30,019 B | 200 · 98,111 B png | — |
| article pdf（HighQualitySoftwareEnginnering） | #1 | 200，84 页 | `/pages/0` 200 · 13,894 B png | 200 png | PDF 无 /Info；页面可渲染 |

* 汇总：manifests 13/13 OK；固定页首图 7/7 200 且为合法图片（jpeg/png）；reflowable 内容章 5/6 有实质文本（GED 为图片型，`html_len=128` 但含 img；单列说明）；封面 11/13（2 个无封面属预期，见上）；`/read/works/{id}/pages` 对 reflowable 返回空 `pages` + 章节列表（符合契约）。

### 5.9 跳过与边界情况

* `capitulo-NN/*.webp`（4483）与 `Bugle Call` 的 356 个 loose jpg、`novels` 的 40 jpg+3 png 均被跳过、未建 work（`The Greatest Estate Developer` 只入库 222 个 EPUB；`The Bugle Call` 只入库 88 个 cbz）。图片文件夹不支持（`scanner` 按扩展名只收 reflowable/fixed 格式；`img_dir` 未实现）——**已知限制**，与 Luthesca 的 `img_dir` 行为差异（Luthesca 也仅把 raster 计为 skipped）。
* `.archive.sqlite3`、`sh.sh`×2、`fix_epub_meta.py`、`download.py`、`core.84176/84548/84588`（~218 MB×3）均被跳过；scanner 未尝试读取 core dump（discovery 只看扩展名）。
* `mangas/thumbnails/*` 在 root 外，未入库。
* `The Greatest Estate Developer` 的 222 个 EPUB 无封面（§5.8）、`author=Unknown`（§5.4）、标题 `Capítulo N` / filename `N`（§5.3）；`capitulo-NN` 目录与 `N.epub` 一一对应但 scanner 不做目录-卷关联（只把 webp 目录当非媒体跳过）——若希望“第 N 章封面/页面来自 capitulo-NN”，需额外 fallback（本报告列为可选改进，非缺陷）。
* `novels/RE: Zero/init.html` 被当作独立 work 入库（标题 `init`、1 章、14 KB 存档页），系列 `RE: Zero` 47 works 含它；是否应跳过/并入某卷是产品决策（§11）。

---

## 6. 外部 metadata Identify（基线）

> **最终（§10.7–§10.9）**：以下 §6 是**基线**结果（clean any 32/33、above 30/33；人工 18 correct / 5 wrong / 4 ambiguous；ranobedb 404、hardcover 400、ID/URL/ISBN 直查 0 候选或 score 0）。最终版：clean above 26/33、default above 25/33、stored above 3/12；人工 27 个应匹配中 clean 19 correct / 7 wrong / 1 below、default 19 correct / 7 wrong / 1 none、oracle 22/27；above 精确率 63%→77–80%；expected-no-match 假阳性 2→0；magic 11 用例（ID/URL/openlibrary:id/book-ISBN 1.0；`Title - Author` 1.0；manga-ISBN 0 为 kind 设计）；AniList 429 5 次入 `failed_providers`；RanobeDB 恢复、Hardcover 缺 key。详见 §10.7–§10.8。

**设置**：6 家 provider 全开（AniList、MangaDex、MangaUpdates、RanobeDB、OpenLibrary、Hardcover，默认公网 base_url），`allow_private_provider_endpoints: true`（只影响“配置的 provider base URL”允许 loopback；封面仍 strict）；真实外网请求（无 mock）。每个样本 `GET /read/works/{id}/identify?q=…&limit=10`，串行执行，约 3–4 s/查询（6 家 provider 串行调用；ranobedb/hardcover 失败也要等响应）。33 个 clean + 12 个 stored，共 45 次查询，耗时 148 s。

### 6.1 样本与 clean-query 结果（33 个；人工判定见 §6.4）

| key | 库 | 格式 | clean query | top（provider: title） | score | ≥0.78 | 人工 | stored-title 查询（≤12 个）→ top / score |
| --- | --- | --- | --- | --- | ---: | :---: | --- | --- |
| vinland-saga | Mangas | pdf | Vinland Saga | anilist: Vinland Saga | 1.000 | ✅ | correct | `Vinland Saga Vol.01` → VINLAND SAGA 0.926 |
| vagabond | Mangas | cbz | Vagabond | anilist: Vagabond | 1.000 | ✅ | correct | `Vol. 01 [Caps. 001-010]` → 01 0.702 |
| golden-kamuy | Mangas | cbz | Golden Kamuy | anilist: Golden Kamuy | 1.000 | ✅ | correct | `Golden Kamuy - Satoru Noda - Vol. 11` → Golden Kamuy dj - Datura 0.753 |
| tokyo-ghoul | Mangas | cbz | Tokyo Ghoul | anilist: Tokyo Ghoul | 1.000 | ✅ | correct | `Tokyo Ghoul - Capítulo 10 [ShadowCam]` → Tokyo Ghoul - zakki 0.762 |
| trigun | Mangas | cbz | Trigun | anilist: TRIGUN | 1.000 | ✅ | correct | — |
| trigun-maximum | Mangas | cbr | Trigun Maximum | anilist: Trigun Maximum | 1.000 | ✅ | correct | `Trigun Maximum - Volume 01` → Trigun Maximum 0.820 |
| jojo-part-7 | Mangas | cbr | JoJo no Kimyou na Bouken Part 7 Steel Ball Run | mangadex: JoJo no Kimyou na Bouken: Part 7 - Steel Ball Run | 1.000 | ✅ | correct | `Vol. 100 [Caps. 077 - 080]` → 100 0.598 |
| jojolion | Mangas | cbr | JoJolion | openlibrary: JOJOLION Vol.19 | 0.907 | ✅ | **wrong** | `JoJolion - Vol. 20 [Caps. 079 - 082]` → JoJo…Part 8: JoJolion 0.610 |
| mob-psycho | Mangas | pdf | Mob Psycho 100 | anilist: Mob Psycho 100 | 1.000 | ✅ | correct | — |
| blood-on-the-tracks | Mangas | cbz | Blood on the Tracks | anilist: Blood on the Tracks | 1.000 | ✅ | correct | `Blood on the Tracks v01 (2020) (Digital) (LuCaZ)` → Bless the Blood 0.625 |
| hells-paradise | Mangas | cbz | Hell's Paradise | openlibrary: Hell's Paradise | 1.000 | ✅ | correct | — |
| centuria | Mangas | cbz | Centuria | anilist: Centuria | 1.000 | ✅ | correct | — |
| the-boxer | Mangas | cbz | The Boxer | anilist: The Boxer | 1.000 | ✅ | correct | `The Boxer 001 (2020) (Digital) (YameteOnii-sama)` → The Boxer 0.840 |
| bugle-call | Mangas | cbz | The Bugle Call: Song of War | anilist: The Bugle Call: Song of War | 1.000 | ✅ | correct | `c001: Dreams of Sound` → Winsor McCay 0.549 |
| greatest-estate-developer | Mangas | epub | The Greatest Estate Developer | anilist: The Greatest Estate Developer | 1.000 | ✅ | correct | **`100` → anilist: 100 1.000（无关漫画，wrong）** |
| kenki-renka | Mangas | cbz | Kenki Renka Re:Zero kara Hajimeru Isekai Seikatsu Shinmeitan | anilist: Kenki Renka: Re:Zero kara Hajimeru Isekai Seikatsu†Shinmeitan | 1.000 | ✅ | correct | — |
| konosuba | Novels | epub | Konosuba | openlibrary: Konosuba | 1.000 | ✅ | correct | `KonoSuba - Volume 01 [Yen Press][Kobo]` → Kono Subarashii Sekai… 0.692 |
| overlord | Novels | epub | Overlord | anilist: Overlord | 1.000 | ✅ | **ambiguous** | — |
| mushoku-tensei | Novels | epub | Mushoku Tensei | mangaupdates: Mushoku Tensei dj - LAVA | 0.927 | ✅ | **wrong** | — |
| lord-of-mysteries | Novels | epub | Lord of Mysteries | anilist: Lord of Mysteries | 1.000 | ✅ | **ambiguous** | — |
| shadow-slave | Novels | epub | Shadow Slave | mangadex: Shadow Slave | 1.000 | ✅ | **ambiguous** | — |
| omniscient-reader | Novels | epub | Omniscient Reader's Viewpoint | mangaupdates: Omniscient Reader's Viewpoint (Novel) | 0.966 | ✅ | correct | — |
| coiling-dragon | Novels | epub | Coiling Dragon | anilist: Coiling Dragon | 1.000 | ✅ | correct | — |
| release-that-witch | Novels | epub | Release that Witch | anilist: Release that Witch | 1.000 | ✅ | **ambiguous** | — |
| deep-sea-embers | Novels | epub | Deep Sea Embers | openlibrary: Deep Sea | 0.907 | ✅ | **wrong** | — |
| tbate | Novels | epub | The Beginning After The End | mangadex: The Beginning After The End | 1.000 | ✅ | correct | — |
| re-zero | Novels | epub | Re:Zero | anilist: Kenki Renka: Re:Zero kara Hajimeru Isekai Seikatsu†Shinmeitan | 0.860 | ✅ | **wrong** | — |
| apotecaria | Novels | epub | Apotecaria | openlibrary: Apotecaria de Santa Maria de Vallbona | 0.860 | ✅ | **wrong** | — |
| guerra-dos-chips | Books | epub | A guerra dos chips Chris Miller | mangaupdates: Daiya no A dj - Dog Handler Chris | 0.630 | ❌ | wrong | — |
| capella-fanfic | Books | epub | Capella IF Uma Estrela que Pertence Só a Você | mangaupdates: Daytime Star | 0.585 | ❌ | wrong（预期无匹配） | — |
| article-hqse | Articles | pdf | HighQualitySoftwareEnginnering | —（0 候选） | — | ❌ | no_candidate（预期） | — |
| doujin-nhentai-234744 | Doujinshi | cbz | A29S2B NieR Automata | mangaupdates: Automata | 0.860 | ✅ | **wrong**（预期无匹配；假阳性） | — |
| doujin-nhentai-448244 | Doujinshi | cbz | The Escort and the Flower Girl Final Fantasy 7 | mangaupdates: Final Fantasy | 0.860 | ✅ | **wrong**（预期无匹配；假阳性） | — |

> 说明：`golden-kamuy` 的 stored 查询用 `Golden Kamuy - Satoru Noda - Vol. 11`（12 个 stored 上限内最早样本之一）；`guerra-dos-chips`/`capella-fanfic` 因 stored 上限 12 未跑 stored 变体。完整 10 候选/查询见 `identify.json`。

### 6.2 匹配率与失败归因

| 指标（基线） | 数值 |
| --- | --- |
| clean 查询：any_candidate | **32 / 33（97.0%）**（唯一 0 候选 = article-hqse，预期） |
| clean 查询：top_score ≥ 0.78 | **30 / 33（90.9%）**（未过阈值：guerra 0.630、capella 0.585、article 无候选） |
| clean 查询：above ambiguity margin（≥0.78 且 top−runner-up ≥0.08） | **4 / 33（12.1%）**（见 §6.3 的重要发现） |
| clean top score 均值 / 最大 | 0.920 / 1.000 |
| stored 查询（12）：any / ≥0.78 / above-amb | 12/12（100%）/ **4/12（33.3%）** / 2/12 |
| default（stored 优先，33）：any / ≥0.78 | 32/33（97.0%）/ **22/33（66.7%）** |
| 按预期：`match` 27 个 | any 27/27、≥0.78 27/27；但人工 top-1 仅 **18 correct / 5 wrong / 4 ambiguous**（见 §6.4） |
| 按预期：`uncertain` 2 个（kenki、guerra） | kenki correct（1.000）；guerra wrong（0.630） |
| 按预期：`no_match` 4 个（capella、article、2 doujinshi） | article 0 候选正确；capella 0.585（below，无害）；**doujinshi 2 个 0.86 假阳性（above threshold）** |

**provider 维度（clean 33 次查询；失败来自日志增量归因）**：

| provider | 有候选的查询数 | 候选总数 | 排第一 | 失败次数 | 错误 |
| --- | ---: | ---: | ---: | ---: | --- |
| anilist | 23 | 54 | 18 | 0 | — |
| mangadex | 19 | 30 | 3 | 0 | — |
| mangaupdates | 30 | 128 | 6 | 0 | — |
| openlibrary | 24 | 107 | 5 | 0 | — |
| ranobedb | 0 | 0 | 0 | **33 / 33** | `provider ranobedb returned HTTP 404`（每次查询都失败） |
| hardcover | 0 | 0 | 0 | **33 / 33** | `provider hardcover returned HTTP 400`（每次查询都失败；无 API key，且 `MetadataProviderConfigDto` 没有 `api_key` 字段可配） |

* 结论：**4/6 家可用**（anilist/mangadex/mangaupdates/openlibrary），RanobeDB 与 Hardcover 在基线实际不可用（ranobedb 的路径/端点疑似不对，返回 404；hardcover 需要 token/API key，400）。每次查询固定多耗 2 个失败请求；`identify_search` 串行等 6 家（含失败），是 3–4 s/查询的主因之一。
* 基线 DTO 只有 `{work_id, query, candidates, providers_enabled}`：**无法从响应区分“provider 失败”与“0 候选”**；失败只能从服务端日志 `metadata provider search failed` 归因（每条 WARN 含 provider + 错误，无响应体泄漏）。最终版计划加 `failed_providers`/`provider_status`（§10 验证）。
* 基线 `identify_search` **没有按 `supported_kinds` 过滤**：`ProviderSearchRequest.kind` 被传入但 provider 实现忽略；6 家全部被调用（对 Books/Articles/Doujinshi 也请求 anilist/mangadex/mangaupdates/ranobedb）。与 `docs/operator.md §12` 的“only enabled providers for the work's kind are queried”不符（文档/实现不一致；最终版计划修，§10 验证）。
* 失败分类（对“应匹配”样本）：① **匹配排序/媒介问题**（JoJolion、Mushoku、Deep Sea、Re:Zero、Apotecaria、Overlord、LoM、Shadow Slave、Release that Witch）；② **标题 noisy**（stored 12 中 7 wrong + 2 below；`100` 精确误配）；③ **provider 覆盖/收录**：Deep Sea Embers、Apotecaria、Mushoku 小说版在 4 家可用 provider 中无/弱条目；pt-BR 译名（Guerra）无条目；④ **预期无匹配**：Doujinshi/同人/文章；⑤ **网络/服务**：ranobedb 404、hardcover 400（不阻塞其它 provider）；⑥ **CBR/PDF**：无内嵌元数据导致只能文件名（Vinland/Mob Psycho/JoJo 用干净文件名仍匹配成功）。
* 结论：**不能把“30/33 above threshold”当作 91% 准确率**；人工看 clean top-1 正确率为 18/27 = 66.7%（应匹配集），全样本 19/33 = 57.6% correct。真正可直接自动采纳（阈值得分+边际）的只有 4/33，其中 2 个还是错的 → 自动匹配必须改排序/去重策略（§6.3、§11）。

### 6.3 关键发现：跨 provider 同名并列 + 单实体打分 → 自动匹配不可用

`matcher.rs` 的自动判定策略：`ACCEPT_THRESHOLD=0.78`、`AMBIGUITY_MARGIN=0.08`（`evaluate_candidates`：best ≥0.78 且 best−runner-up ≥0.08 → Accept）。审计按响应（已按 score 降序）计算 `above_ambiguity`：**33 个 clean 里只有 4 个通过**：
* `bugle-call`（1.000 vs 0.908 → 通过，correct）
* `konosuba`（1.000 vs 0.860 → 通过，correct）
* `apotecaria`（0.860 vs 0.752 → 通过，**wrong**：OpenLibrary 中世纪书）
* `doujin-nhentai-234744`（0.860 vs 0.658 → 通过，**wrong**：generic "Automata"）

其余正确匹配大量因 **runner-up 是另一家 provider 的同一标题（同样 1.000）** 而 gap=0：如 `Vinland Saga`（anilist 1.000 vs mangadex 1.000）、`Vagabond`（anilist vs mangadex 同题）、`Tokyo Ghoul`（AniList 同 provider 两个同题条目 1.000/1.000）、`Trigun`（AniList 两个 1.000）、`Blood on the Tracks`（anilist 1.000 vs openlibrary 1.000）、`Coiling Dragon`（anilist 1.000 vs openlibrary 1.000）、`TBATE`（mangadex 1.000 vs mangaupdates 1.000）等。**若把 `evaluate_candidates` 直接接到 auto-match，结果将是：正确条目几乎全被判 Ambiguous 而被拒绝/入队，反而少数错误条目被自动接受。** 建议（对最终版 auto-match）：① 先按 normalized title 跨 provider 合并同题候选（保留每 provider 的 id/来源），同一作品的不同 provider 条目不算“歧义”；② 同 provider 多个同题条目再按 medium/kind/author/year 排序（`Overlord` 漫画 vs 小说；`Re:Zero` 外传 vs 本篇；`Tokyo Ghoul` 两个同题 1.000）；③ 对 `dj|doujinshi|anthology|fanbook|illustration|artbook|novel|adaptation` 做惩罚或按 `work.kind` 加权；④ 对 `OpenLibrary` 单卷记录（`JOJOLION Vol.19`、`Vagabond, Vol. 6`）降权，优先 series/volume 级条目的 `title` 精确匹配；⑤ 对“标题完全一致但不同媒介”的案例，auto-match 宁可入 review queue 也不要自动采纳（Overlord/LoM/Shadow Slave/Release that Witch 都是 top 标题对、媒介错）。
（注：实际 `evaluate_candidates` 排序细节需以 `matcher.rs` 为准；审计只基于 API 返回的 `score` 与候选顺序计算，未改分。以上为实测分布与建议。）

### 6.4 人工判定（45 条；`manual-judgments.json`）

**clean 33 条**：correct 19、wrong 9、ambiguous 4、no_candidate 1。其中 `expect=match` 27 条：**correct 18、wrong 5（jojolion、mushoku-tensei、deep-sea-embers、re-zero、apotecaria）、ambiguous 4（overlord、lord-of-mysteries、shadow-slave、release-that-witch）**；`uncertain` 2：kenki correct、guerra wrong；`no_match` 4：article no_candidate（正确）、capella wrong（0.585 无害）、doujin×2 wrong（0.86 假阳性）。

* ambiguous 细节：`Overlord` top=AniList 85934（2014，作者 Fugin Miyama=漫画版）；小说版 AniList 85976（2012，Kugane Maruyama/so-bin）同分 1.000 排第 2；`Lord of Mysteries` top=AniList 188249（2025；MangaUpdates `Lord of Mysteries (Novel)` 0.948 第 3）；`Shadow Slave` top=MangaDex 2026 漫画改编（作者 Guiltythree）；`Release that Witch` top=AniList 108152（作者 Yuewen Manhua=漫画版；原小说作者 Er Mu）。
* wrong 细节：`JoJolion` top=OpenLibrary `JOJOLION Vol.19`（单卷，作者 Shueisha）0.907；正确系列 AniList 55515 第 2 0.860、MangaDex/MangaUpdates 0.860 第 3–6。`Mushoku Tensei` top=MangaUpdates `Mushoku Tensei dj - LAVA` 0.927（同人）；正确 AniList 85470 `Mushoku Tensei: Jobless Reincarnation` 第 7 0.878。`Deep Sea Embers` top=OpenLibrary `Deep Sea`（Annika Thor，无关）0.907；top10 无正解。`Re:Zero` top=AniList 外传 `Kenki Renka…` 0.860；本篇 AniList 85737 第 6 同分 0.860（并列取序）。`Apotecaria` top=OpenLibrary 中世纪书 0.860；`The Apothecary Diaries` AniList 99022/99026 仅 0.752（低于阈值）。
* **stored 12 条**：correct 3（vinland 0.926、trigun-maximum 0.820、the-boxer 0.840）、wrong 7（vagabond `01` 0.702、golden-kamuy dj 0.753、tokyo-ghoul zakki 0.762、jojo-part-7 `100` 0.598、blood `Bless the Blood` 0.625、bugle-call `Winsor McCay` 0.549、GED `100`→AniList `100` 1.000 精确误配）、below_threshold 2（jojolion top 标题其实正确 0.610；konosuba top 为正确系列 romaji 0.692）。→ **标题清洗/采用声明标题是 identify 生效的前提**：`100` 这种纯数字 stem 会以 1.000 精确命中无关条目。

### 6.5 特殊查询形式（provider:id / URL / ISBN / 作者/年份提示；`magic.json`）

| 形式 | q | 候选数 | top（provider: title） | score | 失败 provider | 解释 |
| --- | --- | ---: | --- | ---: | --- | --- |
| provider:id（AniList） | `anilist:30642` | **0** | — | — | —（仅 anilist 被查询，未失败） | `magic.provider_id` 被解析但未直查；`effective_query` 退回 raw `"anilist:30642"` 当文本搜 → 0 |
| provider URL（AniList） | `https://anilist.co/manga/30642` | **0** | — | — | — | 同上；URL 仅用于解析 provider/id，未直查 |
| ISBN（Dune） | `isbn:978-0-441-17271-9` | 1 | openlibrary: Dune | **0.000** | ranobedb、hardcover | ISBN 被解析为 effective query 并走 OpenLibrary 搜索 → 命中 Dune；但 score 用 `"isbn:978-…"` 与标题 `Dune` 比较 → 0.0，永远低于阈值 |
| provider:id（OpenLibrary） | `openlibrary:OL893414W` | **0** | — | — | — | 同 provider:id（未直查） |
| title + author（plain） | `Vagabond Takehiko Inoue` | 5 | mangaupdates: Vagabond | 0.870 | ranobedb、hardcover | 整串传给 provider：AniList 掉出、MangaUpdates 命中；比 clean `Vagabond`（AniList 1.000）差 |
| title - author（hint 形式） | `Vagabond - Takehiko Inoue` | 5 | mangaupdates: Vagabond | 0.820 | 同 | 整串传给 provider：AniList 消失；MangaUpdates 候选 `authors=[]`，author hint 权重为 0 → 0.82 |
| title（year hint） | `Vagabond (1998)` | 5 | mangaupdates: Vagabond | 1.000 | 同 | 年份 hint 未破坏召回；top 1.000；但 AniList 未在 top（provider 搜索用整串） |
| title - author（hint 形式） | `Golden Kamuy - Satoru Noda` | 5 | mangaupdates: Golden Kamui | 0.793 | 同 | 同 `Vagabond - …`；AniList 消失 |
| title + author（plain） | `Golden Kamuy Satoru Noda` | 5 | mangaupdates: Golden Kamuy dj - Datura | 0.918 | 同 | 同；甚至命中 dj |

* 结论：`docs/operator.md §12` 声称“query parser understands provider:id prefixes, provider URLs and ISBNs; a provider hint restricts the search to that provider”只实现了“hint 限制 provider 集合”；**ID/URL 直查没有接线，ISBN 命中但分数为 0**；`Title - Author`/`Title (Year)` 的 author/year hint 只作用于本地重排，却把整串发给 provider 搜索，导致召回下降（应只给 provider 标题部分，或直查）。最终版计划“magic ID/ISBN 直查”（§10 重测）。
* 另注：当前 `matcher.rs` 的 author/year hint 解析用 ` - `/` by `/` (YYYY)` 形式；`golden-kamuy` 的 stored 标题 `Golden Kamuy - Satoru Noda - Vol. 11` 会被 `score_candidate` 解析出 author 提示 `Satoru Noda - Vol. 11`（含卷号）→ 进一步扭曲分数；标题清洗后此问题自然消失。

---

## 7. Apply → review queue → approve/reject（基线）

> **最终（§10.9–§10.11）**：以下 §7 是**基线**行为（approve 3 / reject 1、2 外部封面、SSRF 拦截、无 authors 写入）。最终版：同样 4 步 + **authors 写入（3/3）**、`metadata_source`/`cover_source=external`/`metadata_json` 合并、SSRF 拦截且保留旧封面；新增 review/locks/auto-match/dismiss 路由实测（locks 409、dismiss work 不变、auto-match 0/3 skipped、warm rescan 5/5 保留）；preserve-check（22:57 FINAL）验证外部元数据/封面/锁跨强制重提取保留。详见 §10.9–§10.11。

流程：`POST /read/works/{id}/identify/apply`（`write:progress` + CSRF；admin 会话）→ 期望 `{work, applied:false, queued_for_review:true}` → `GET /admin/metadata/queue?status=pending` → `POST /admin/metadata/queue/{item_id}/approve|reject` → 核对 `/read/works/{id}`、`/admin/metadata/queue`、`/admin/activity?kind=metadata`、封面字节（`/read/artwork/work/{id}/cover`）与只读 DB 行。

| 角色 | 动作 | work | 候选（provider:id） | apply 响应 | 队列 | 结果（before → after） | 封面 | metadata_source |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| approveManga | approve | #1139 `Vinland Saga Vol.01` | anilist:30642 `Vinland Saga` 1.000（cover s4.anilist.co） | 200，`applied:false, queued_for_review:true` | item #1 pending=1 → approve 200（585 ms）→ `approved` | title `Vinland Saga Vol.01` → **`Vinland Saga`**；year 变（2005）；overview 由空 → AniList 858 字符；tags 不变（空）；palette 4280889944 → 4293338404 | **成功**：approve 拉取外部封面 `s4.anilist.co/...bx30642-...jpg` → 200，54,599 B jpeg；`/read/artwork/work/1139/cover` 由原 PDF 渲染 1.25 MB png 替换为 jpeg；cover_url 仍为 `/api/v1/read/artwork/1139/cover` | `anilist`（detail + DB `metadata_json.metadata_source`） |
| approveNovel | approve | #86 `KonoSuba - Volume 01 [Yen Press][Kobo]` | openlibrary:OL19728091W `Konosuba` 1.000（cover covers.openlibrary.org） | 200，queue item #2 | approve 200（2,040 ms）→ `approved` | title → **`Konosuba`**；author 不变（`Natsume Akatsuki and Kurone Mishima`，候选作者 暁なつめ未写入，见下）；year 不变（2017）；overview 不变（候选空）；palette 变 | **成功**：`covers.openlibrary.org/b/id/13619719-M.jpg` → 200，23,904 B jpeg；替换原封面（1,405,002 B） | `openlibrary` |
| ssrfTest | approve | #1102 `Vol. 01 [Caps. 001-010]`（Vagabond） | anilist:30656 `Vagabond` 1.000；**payload 覆盖 `cover_url=http://127.0.0.1:1/ssrf-test-cover.jpg` + `tags:["Action","Adventure"]`** | 200，queue item #3 | approve 200（17 ms）→ `approved` | title → **`Vagabond`**；year/overview 更新；**tags 写入 `["Action","Adventure"]`**；palette **不变**（4282874035）；旧封面保留（293,376 B jpeg） | **SSRF 拦截成功**：strict client 拒绝 loopback → `CoverOutcome::Skipped`；activity `metadata.cover` warning：`cover skipped for work #1102: blocked non-public cover URL`；metadata 仍应用 | `anilist` |
| reject | reject | #2 `Capella IF — Uma Estrela que Pertence Só a Você — Bela Ilusão` | mangaupdates:78167149035 `Daytime Star` 0.585（无关；故意选错候选入队） | 200，queue item #4 | reject 200（2 ms）→ `rejected`；最终队列 pending **0**（4 条：3 approved + 1 rejected） | work **完全未变**：title/author/year/overview/tags/cover/palette 全同；`metadata_json` 仍只有 `authors/has_cover/tags`，无 `metadata_source` | 未尝试（reject 不抓封面） | `null` |

补充：
* 3 次 approve 均写入 `metadata_json` 键：`authors`（文件摄取时的 `[]` 或原列表）、`has_cover`、`identified_at`、`metadata_source`、`provider_id`、`tags`（基线键集合；最终版应保留/合并新增的 `source`/`sources` 等文件摄取键——由 metadata 的 `metadata_store` 实现，§10 验证重扫后保留）。
* 活动日志（`/admin/activity?kind=metadata`）：`metadata.identify`、`metadata.apply`、`metadata.reject`、`metadata.cover`（warning）均记录，消息不含 URL 之外敏感内容（cover warning 只写原因）。
* **已知缺口（基线代码，实测证实）**：
  1. `ApplyIdentifyRequest` 没有 `authors` 字段，`identify_store::candidate_json()` 也不序列化 `StoredCandidate.authors` → approve 时 `candidate_authors` 永远 `None` → **通过 identify apply 无法写入作者**（Overlord 的漫画候选作者、Konosuba 的 暁なつめ 都不会替换现有 author）。但 `docs/operator.md §12` 写“applies … authors”，`StoredCandidate` 里也有 `authors` 字段——实现与文档不一致。修复前建议：在 `ApplyIdentifyRequest` 增加可选 `authors: Vec<String>`（或客户端从候选带 `authors`），`candidate_json` 序列化，approve 使用。
  2. 候选 `IdentifyCandidate` 没有 `tags` 字段（provider 解析器不产 tags）；apply 的 `tags` 只能由客户端自带（本次 SSRF 测试显式传 `["Action","Adventure"]` 验证写路径正常）。若产品期望“apply 后获得 provider 的 tags”，需要 provider 解析 tags + 候选 DTO 增加 `tags`（可选）。
  3. `validate_apply`：`title` 1–512、`overview` ≤8000、`year` 1000–2999、`cover_url` http(s) ≤2048、tags ≤60×100；本次候选均通过。AniList 的 overview 可能超过 8000 字符（本次 Golden Kamuy 823、Vinland 858 未触发；长简介作品会 422）——建议截断或放宽。
  4. `metadata_source` 只有 `"anilist"` / `"openlibrary"` 等 provider id；候选的 `provider_id` 也写入 `metadata_json.provider_id`；`/read/works/{id}` 的 `metadata_source` 由 `metadata_json.metadata_source|provider|matched_provider` 推导（当前逻辑 OK）。
* 封面替换行为：approve 成功后外部封面成为 work 的 `cover_url` 目标（`/read/artwork/work/{id}/cover` 返回新图）；re-scan 是否保留外部封面/元数据由 metadata 的 `metadata_store` 处理（§10 验证）。

---

## 8. 只读 guard 验证

> **最终（§10.12）**：marker 22:41:37（冷扫前）→ 冷扫后 / after-scan / after-all-phases / postfinal / preserve-check 均 **0 条**；literature 文件数 6060 不变；全流程 0 写入。

| 阶段 | 时间（UTC） | `find <literature> -xdev -newer <marker>` 结果 |
| --- | --- | --- |
| marker 创建（冷扫前） | `2026-12-25T01:10:25.998Z`（22:10:25 local） | — |
| 冷扫完成后（手工 `find`） | 22:21 | **0 条**（`cold-scan.json` 同批；5 库 1167 works 全部入库后） |
| 脚本 attach 热扫后（`guards.json: after-scan`） | 01:26:5x | **0 条** |
| 全部审计阶段后（after-all-phases：catalog/detail/reader/groundtruth/identify/magic/apply） | 01:29:5x | **0 条** |
| 最终运行（脚本自建 marker，扫描前 + 扫描后 + 全部阶段后） | 见 `final/guards.json` | **0 条**（marker 22:41:37 冷扫前；冷扫后手工 `find -newer` 0；after-scan 0；after-all-phases 0；postfinal/preserve-check 各自 0） |

* 命令：`find /home/rplakama/Projects/litelature-dir -xdev -newer /tmp/vundabar-lit-baseline/guard-marker -print`（`-xdev` 仅避免跨挂载；包含文件与目录 mtime 检查；sshfs 上 `relatime` 的 atime 变化不计）。
* 目录文件计数不变：扫描前后 `find -type f | wc -l` = 6060；inventory walk 无 error。
* 审计脚本没有在 literature 内创建任何 marker/temp/cache；scan 页面缓存位于 `cache_dir/pages`、封面位于 `cache_dir/artwork`、DB 位于 data dir（均在 `/tmp/vundabar-lit-*`）。
* 未调用任何会写库目录的接口（未 POST trickplay、未写 progress/bookmark；只写了临时 DB 的 review queue + 3 个 work 的 apply 元数据）。

---

## 9. 与 Luthesca 能力对照（基线 → 最终；基于 `Luthesca/README.md`、`Luthesca/docs/moontier/expected-metadata.md`、`docs/operator.md §12`、`TASKS.md W3-S6`、`docs/metadata-review.md`）

| 能力 | Luthesca（README/expected-metadata） | Vundabar 基线（实测） | 最终（§10 更新） |
| --- | --- | --- | --- |
| 6 家 provider 接入（AniList/MangaDex/MangaUpdates/RanobeDB/OpenLibrary/Hardcover） | 是（Hardcover 可选 API key） | 6 家均已接线；真实外网 4 家可用（ranobedb 404、hardcover 需 key 且无配置字段） | **5/6 可用**：RanobeDB 修复（0 失败、19 候选；基线 33/33 404）；AniList 5 次 429（`failed_providers` 正确记录，候选由他 provider 补上）；Hardcover 无 key → 15× `missing_api_key`（ok=false，不计 failed）；MangaDex/MangaUpdates/OpenLibrary 0 失败 |
| 手工 Identify 搜索 + 候选评分 | 是 | 是；`GET /read/works/{id}/identify` 返回 candidates（按 score 降序）+ `providers_enabled`；默认 10、上限 25 | 同 + `failed_providers`/`provider_status`（待验证） |
| 按 work kind 过滤 provider | 是 | **否**（6 家全查；文档说按 kind） | **是**（manga→anilist/mangadex/mangaupdates；novel→anilist/ranobedb/openlibrary/hardcover；book→anilist/openlibrary/hardcover；comic→anilist/mangadex/mangaupdates；显式 provider:id/URL 可越权）；⚠️ GED EPUB→novel 映射导致 AniList manhwa 被过滤（post-final 回退 MANGA/ONE_SHOT，见 §10.14） |
| provider 失败可观测性 | — | 仅服务端 WARN 日志；DTO 无 per-provider 状态 | **已实现**：`provider_status`（逐 provider candidates/ok/error）+ `failed_providers`；错误类别如 `http_status_429`、`missing_api_key`（后者不计 failed） |
| provider 健康检查 / ping | 有 ping 能力（Luthesca 文档提及） | **无**（无 `/admin/metadata/providers/ping` 或等价路由） | **仍无**独立 ping 路由（范围外；`provider_status` 提供逐查询健康信号） |
| 自动匹配（auto-match，扫描/定时触发，40%–100% 可配最低分） | 是（review queue 40–100% configurable minimum） | **无**：扫描不调用任何 provider；无 auto-match 路由/设置；无 review 阈值配置 | **手动 `POST /admin/metadata/match` + job 轮询 + AutoAccept 规则已实现**（score ≥0.90 且 margin ≥0.08，或跨 provider 同 normalized title 共识；不改 title；只补缺失 + 换外部封面；写 `auto_matched*`）；**真实库 3/3 skipped、0 matched**（golden-kamuy 被 `Official Colored` 0.939 变体判歧义；the-boxer 被 `Boxer (KAMIYA Minoru)` 1.0 判歧义；deep-sea 正确跳过）；无定时/扫描触发、无阈值配置、无 per-provider 限速/队列持久化 |
| 人工审查队列（approve/reject） | 是 | **有**：apply 入队 → admin queue → approve/reject；实测通过（§7） | 同 |
| 字段锁（Do Not Match）/ 重扫保留外部元数据 | 是 | 基线无 `metadata_json` 锁/保留（重扫会覆盖；metadata_store 正在加） | **已实现**：`GET/PATCH /admin/metadata/locks`、`do_not_match`、`POST match` 对锁 work 409；`purge_work_content_keep_cover` + 合并保留 external metadata/cover/调色板/锁（22:57 FINAL preserve-check PASS）；warm rescan 5/5 保留 |
| 直接 URL / provider ID / ISBN 查询 | 是 | **否/部分**：ID/URL 解析后未直查（0 候选）；ISBN 命中 OpenLibrary 但 score=0；无 `provider:id`→条目直取 | **已实现**：`provider:id`、provider URL、`openlibrary:id`、book/novel 类 ISBN → 1 候选 1.0；manga 类 ISBN 0 候选（kind 过滤，无 ISBN-capable provider，非 bug）；`Title - Author`/`(year)` → 1.0；plain `Title Author` 仍弱（0.727/0.752）；pt-BR 无条目（0.45 below） |
| 候选封面抓取（strict SSRF）与替换 | 是（SSRF-guarded matched covers） | **有**：approve 用 strict client 抓取；成功 2/2；loopback 被拦截并记 warning（§7） | 同 |
| `metadata_source` / 来源可追溯 | 有 | 有（`metadata_source` + `metadata_json.provider_id/identified_at`）；文件摄取来源键（`source`/`series_source`/…）基线无，最终加 | **已实现**：`metadata_source`/`provider_id`/`identified_at` + `source`/`sources{title,author,series,order,tags,language,year,overview,cover}`/`comicinfo_fields`/`series_source`/`series_order*`/`folder_series`/`cover_source`/`has_cover`/`publisher` 等；apply 合并保留；`auto_matched*` 仅 auto-match 写入（本次 0） |
| 声明元数据优先级（ComicInfo/OPF/PDF/folder/filename） | 是（ComicInfo 全字段、calibre series、filename volume、folder majority、fallback 清洗） | 仅 OPF 部分字段 + stem/folder；ComicInfo/PDF/folder-majority/fallback 清洗均无 | **已实现**：ComicInfo 全字段（CBZ/CBR/CB7；Title/Series/Volume/Number/Writer/Penciller/Summary/Genre/Tags/Language/LanguageISO/Year/CoverDate/Publisher/Manga/Count/Web/Notes/Translator/Inker/CoverArtist/GTIN/Format/AgeRating）、OPF（calibre series/publisher/subjects/tags、首图 fallback）、PDF `/Info`（16/46 有 Info）、folder 清洗 + 60% 多数派、filename order、fallback 标题清洗、`Unknown` 过滤、doujinshi `Series=original` 忽略 |
| 标题清洗（fallback 去 release tags / 附注） | 是 | 否（93.6% noisy） | **已实现**：fallback 标题去 release tags/括号/下划线；声明 title 629/629 采用；raw-stem 1166→375；noisy 启发式 952 中 896 为合法卷/章标题；残留噪音 = Golden Kamuy 31（作者段保留）、doujinshi 15（声明值本身）、`Ch. 0`/`cNNN` 等（见 §10.4） |
| `img_dir`（松散图片目录） | 不实现（raster 跳过，计入 skipped） | 跳过（4483 webp + 356 jpg 不计 works） | 同（已知限制） |

> > 说明：基线阶段本仓库尚无 `docs/metadata-review.md`；**最终阶段该文档已落盘**（metadata 交付：能力对照、`metadata_json` 键清单、路由、auto-match 规则、测试与验证记录、已知限制），本报告的对照同时参考它。基线实现了 manual identify + cover + review queue，**auto-match / locks / threshold / ping / direct lookup 尚未落地**；最终版已实现 auto-match（手动触发）、locks、provider_status/failed_providers、ID/URL/ISBN 直查、authors 写入、外部封面保留；仍无 ping 路由与 auto-match 定时/阈值配置。最终列见上表右列与 §10；auto-match 在真实库 3/3 判歧义跳过（§10.10/§11）。

---

## 10. 最终复跑（修复后）与基线对比

### 10.1 二进制与运行映射（哪次运行对应哪个 binary）

| 运行 | binary 快照（`.nix-state/literature-audit/bin/`） | 构建时间（源路径 mtime 观测；local） | sha256 | `/api/v1/meta` rev | 用途 |
| --- | --- | --- | --- | --- | --- |
| **主 final** | `vundabar-server-final`（= 22:39 构建；已冻结，之后的重建不影响它） | 2026-12-24 22:39:15 | `1b54c81f52491e57e23b9feee70f2b6f386bc32847ae0d635c135300c1a76a79` | `d74be96`（HEAD `d74be96` + 工作区 metadata 改动；`server/target/debug/vundabar-server` 构建时快照） | **冷扫 + attach 审计**（`final/`）；该版本**不含** `LanguageISO` 修复 |
| postfinal（LanguageISO 补丁） | `vundabar-server-postfinal` | 2026-12-24 22:47:22 | `4bebe986f6e5874af610aeffcf8b3801440ba49c1374de5479eeb4fcea6268df` | `3268521` | **Doujinshi-only 小库复扫**（`doujinshi-postfinal/`，全新临时 DB） |
| final2 | `vundabar-server-final2` | 2026-12-24 22:53:16 | `10f22847d8e0da0c9f5cdaa586af2cb7afa7a67ab2a2e43759c36c2f29c7f5e9` | `3268521` | preserve-check 第一次（`preserve-check/`） |
| final3（22:57 FINAL） | `vundabar-server-final3` | 2026-12-24 22:57:25 | `c84dd00a1fbaf90bd012986fa83b2724eb5e59383438c0bb0d22a33e52a6f4ee` | `3268521` | preserve-check 第二次（`preserve-check-final/`）；metadata 声明的 FINAL binary（含 LanguageISO + 外部封面保留） |
| **postfix（addendum 实测）** | `vundabar-server-postfix-9ba71bfc` | 2026-12-24 23:16:14 | `9ba71bfcf57141b8dfaae82b28162cfa350a9bb20867f9bfbc976ff8c28804dd` | `3268521` | Bugle Call 顺序 + GED AniList 回退 **addendum**（§10.14；PASS）；已含全部行为修复（metadata 确认） |
| 最终树 rebuild（post-fix） | `vundabar-server-final-tree-0622944b` | 2026-12-24 23:19:19 | `0622944b8e259b2d667a07b09acf7b423131c536621bf232182a1a0e2cb749b4` | —（未起服；`/api/v1/meta` 未采样） | 同一行为代码的最终 `cargo build`（metadata 确认与 `9ba71bfc…` 行为一致；之后仅 clippy/fmt/测试/文档）；未单独重跑 addendum |
| （路径瞬时值，不作准） | `server/target/debug/vundabar-server` | 22:58:06 观测到 | `c402fe2f…`（metadata 提醒：`cargo test` 会临时覆盖同一路径；之后 `cargo build` 恢复 `c84dd00a…`） | — | 以快照 sha 为准，不引用路径瞬时值 |

* 快照文件用 `cp` 复制，**快照文件自身的 mtime 是复制时刻**（如 `addendum.json → binary.mtime` 为 23:18:06），不是构建时间；表中列的是复制前在 `server/target/debug/vundabar-server` 路径上观测到的构建 mtime（22:39:15 / 22:47:22 / 22:53:16 / 22:57:25 / 23:16:14）。
* 主 final 的 rev 以 `/api/v1/meta` 为准：冷扫时 `git_rev = d74be96`（`final/cold-overview.json`、`final/overview.json` 均记录）；审计开始后仓库 HEAD 被推进到 `26fa86a8`，但冻结的 `vundabar-server-final` 仍是 22:39 构建（`d74be96` + 工作区），因此 `final/` 的所有结果对应 **rev d74be96 + 工作区 metadata 改动**，而非最终 HEAD。`final/run.json → binary` 记录该快照的 sha256。
* **元数据/lead 消息中的 22:47 sha 前缀 `36d90c32…` 与实际采样不一致**：22:48:39 我 `sha256sum` 路径时文件 mtime 为 22:47:22、sha 为 `4bebe986…`（`/api/v1/meta rev=3268521`），已复制为 `vundabar-server-postfinal` 并以它完成 Doujinshi 复扫（`doujinshi-postfinal/run.json → server.binary_sha256` 同时记录路径与快照：**复扫所用确切 binary = `4bebe986…`**）。之后该路径又被重建（22:51:59 `e7ced76c…`、22:53:16 `10f22847…`、22:57:25 `c84dd00a…`）；我未能采样到 `36d90c32…`。`LanguageISO` 修复在 `4bebe986…` 中已生效（见 10.6），在 `10f22847…`/`c84dd00a…` 中同样存在。

### 10.2 冷扫 / 热重扫 / 存储

**冷扫**（`final/cold-scan.json`；22:41:38 触发 → 22:58:12 完成，全新 data dir `/tmp/vundabar-lit-final`，5 库并发，所有 6 家 provider 已启用；marker 22:41:37 在扫描前）：

| 库 | 基线冷扫（`baseline/cold-scan.json`） | 最终冷扫（`final/cold-scan.json`） | 变化/说明 |
| --- | --- | --- | --- |
| Mangas | 628.0 s（945 files） | **994.4 s**（945 files，created 945，errors 0） | +366.4 s（+58%）；见下方归因 |
| Novels | 416.9 s（204） | **404.0 s**（204，0 errors） | −12.9 s，基本持平 |
| Doujinshi | 10.0 s（15） | **18.3 s**（15） | +8.3 s（与 smoke 重叠、sshfs 争用） |
| Books | 1.1 s（2） | **1.2 s**（2） | ≈ |
| Articles | 0.3 s（1） | **0.3 s**（1） | ≈ |
| 合计 | 1167 created / 0 errors | 1167 created / **0 errors** | 冷扫总墙钟 ≈ **994 s（16.6 min）**；max = Mangas |

> **冷扫变慢的归因（诚实说明，不作干净基准）**：final 冷扫不是隔离基准。①新行为成本：GED 222 本图片型 EPUB 现在要解出首张 webp 作封面（`embedded`，+222 次封面提取/落盘）、255 本 CBZ 读 ComicInfo.xml、16 本 PDF 的 `/Info` 与 `mutool info`、222 本 GED 的 OPF 首图 fallback、5 本小说补 OPF/首图封面等；②**并发争用**：22:42–22:44:30 我的 Doujinshi/Books/Articles smoke（15+3 文件）与 22:48–22:49 的 Doujinshi postfinal 复扫（15 文件）读同一 sshfs 挂载；同时段 metadata 的 cargo 构建/测试、web design 改动等也在跑；③3 个库并发持久化（Mangas+Novels+Doujinshi）叠在同一 sshfs 上，WAL 出现 2 条慢语句（1.68 s / 1.83 s，见 `final/server-log-summary.json`：`slow_statements=2`）。基线冷扫时也无其他重负载且 Mangas/Novels 仍并发，但少了 GED 封面与 ComicInfo 读。**结论：冷扫墙钟 628→994 s 不应解读为“提取退化”；热重扫 4.5 s 与每 work 平均成本说明扫描器本身正常；该项只作为“新元数据/封面提取的真实成本 + 同机负载”的观察记录**。

**热重扫**（同 DB，attach 模式 `POST /admin/scan {}`；`final/scan.json`）：总 **4.5 s**（Articles 0.2 s、Books 0.2 s、Doujinshi 0.2 s、Novels 0.8 s、Mangas 3.4 s）；**created 0 / updated 0 / skipped 1167 / errors 0**；`after-scan` guard 0 写入。基线热扫为 4.5 s / 12.1 s（两次）→ 无退化。扫描时 server 日志：2 WARN（冷扫慢语句）/ 0 ERROR / 0 provider 失败（identify 的 provider 失败发生在之后，由 `provider_status`/`failed_providers` 记录，见 10.8；`final/server.err` 全文保留，grep `metadata provider search failed` 可见 5 条 AniList 429）。

**存储与 DB**（`final/cold-overview.json`、`final/overview.json`、`final/db.json`）：

| 项 | 基线 | 最终 | 说明 |
| --- | ---: | ---: | --- |
| data dir | ≈5.06 GB（media.db 4.94 GB） | **5,059,619,648 B（5.06 GB）** | 基本不变（封面/元数据增量被 cache 分走） |
| cache dir | ≈590 MB | **648,959,548 B（649 MB）** | +59 MB ≈ GED 222 张封面 webp + 调色板 |
| library.db / WAL | — | 6,934,528 / 4,214,792 B | — |
| media.db / WAL | — | 4,943,654,912 / 104,553,272 B | `write_epoch=33` |
| DB 行数 | works 1167 / series 80 / authors 62 / tags 22 / work_tags 135 / work_authors 457 / chapters 65013 | **works 1167 / series 80 / authors 69 / tags 130 / work_tags 1255 / work_authors 521 / chapters 65013 / queue 0** | authors +7（ComicInfo Writer、PDF /Info、多作者拆分）、tags +108（ComicInfo Genre/Tags、nhentai Tags） |

### 10.3 摄取质量：基线 → 最终对比

**总表**（`final/summary.json → coverage.aggregate` / `comparison`；与 §5.1 同口径）：

| 维度 | 基线 | 最终 | 变化 |
| --- | ---: | ---: | --- |
| works / series | 1167 / 80 | 1167 / 80 | 0 |
| title 非空 | 1167 | 1167 | 0 |
| 声明 title 被采用（规范化/包含） | 534 / 629 | **629 / 629（100%）** | +95 |
| author 覆盖（works） | 420（36.0%） | **484（41.5%）** | +64 |
| author 声明匹配 | 419 / 690 | **467 / 690** | +48（CBZ Writer 255、PDF /Info 16、doujinshi 15 全中；EPUB 195/196；GED `Unknown` 222 条已过滤） |
| tags 覆盖（works） | 59 | **260** | +201 |
| tag token 召回 | 134 / 1255（10.7%） | **1255 / 1255（100%）** | +1121 |
| distinct tags | 22 | **130** | +108 |
| language 覆盖 | 428 | **573**（主 final；postfinal 修复后 588） | +145（+15 postfinal） |
| language 声明匹配 | 427 / 587 | **572 / 587**（postfinal：587/587） | +145（+15 postfinal） |
| year 覆盖 / 声明 | 98 / 223 | **223 / 223** | +125 |
| overview 覆盖 / 声明 | 22 / 64 | **64 / 64** | +42（ComicInfo `<Summary>`：Trigun 23 + Kenki 19；OPF 22 = 小说 20 + Books 2；GED 无 description） |
| cover 覆盖 / 期望 | 939 / 1166 | **1166 / 1166** | +227（GED 222 + 5 本小说） |
| palette | 939 | 1166 | +227 |
| 系列 folder 组正确 | 80 / 80 | **80 / 80** | 0（标题改为清洗/多数派名） |
| 标题 = 原始 stem（规范化后） | 1166 / 1167 | **375 / 1167** | −791（fallback 清洗 + 声明 title） |

**分库最终覆盖**（`final/summary.json → coverage.per_library`）：

| 库 | works | 声明 title 匹配 | author（works / 声明 / 匹配） | tags（works / token 召回） | language（works / 声明 / 匹配） | year | overview | cover | series（works / 声明 / 匹配） |
| --- | ---: | ---: | --- | --- | --- | ---: | ---: | ---: | --- |
| Mangas | 945 | 409/409 | 271 / 477 / 255（CBZ 255 + PDF `/Info` 16；GED 222 无作者） | 187 / 920/920 | 367 / 367 / 367（Tokyo Ghoul es 145 + GED en 222） | 110 | 42 | 945 | 945 / 255 / 255 |
| Novels | 204 | 203/203 | 196 / 196 / 195 | 57 / 131/131 | 204 / 203 / 203 | 96 | 20 | 203 | 204 / 89 / 88 |
| Doujinshi | 15 | 15/15 | 15 / 15 / 15 | 15 / 201/201 | **主 final 0 / 15 / 0**；postfinal **15 / 15 / 15** | 15 | 0 | 15 | 3/15/0（`Series=original` 被忽略，见下） |
| Books | 2 | 2/2 | 2 / 2 / 2 | 1 / 3/3 | 2 / 2 / 2 | 2 | 2 | 2 | 0 |
| Articles | 1 | 0/0 | 0 / 0 / 0 | 0 / 0/0 | 0 / 0 / 0 | 0 | 0 | 1 | 0 |
| **合计** | **1167** | **629/629** | **484 / 690 / 467** | **260 / 1255/1255** | **573 / 587 / 572** | **223/223** | **64/64** | **1166/1166** | **1152 / 359 / 343** |

**摄取来源分布**（`db.json → metadata_json.sources`，一 work 一主来源）：

| 字段 | 来源分布 |
| --- | --- |
| title | opf 427、comicinfo 202、pdf_info 16、filename 522 |
| author | comicinfo 270、opf 198、pdf_info 16、none 683 |
| language | opf 427、comicinfo 145、filename 1（init.html `en-US`）、none 594 |
| tags | comicinfo 202、opf 58、none 907 |
| year | comicinfo 125、opf 98、none 944 |
| overview | comicinfo 42、opf 22、none 1103 |
| series | comicinfo 255、opf 111、folder 786、none 15 |
| order | comicinfo 255、opf 103、filename 665、none 144 |
| cover（`cover_source`） | first_page 739（CBZ 633 + CBR 60 + PDF 46）、embedded 427（EPUB 全部）、none 1（`init.html`） |
| `series_source` | folder 786、folder_metadata_majority 366、none 15 |
| `series_order_source/kind` | metadata volume 171、metadata chapter 187、filename volume 199、filename chapter 466、none 144 |

**关键验证点（lead/metadata 指定，逐项实测）**：

* **Golden Kamuy**（31 works）：`Golden Kamuy - Satoru Noda - Vol. 11`（**fallback stem 保留**，符合预期）；author `Satoru Noda`、year `2014`、series `Golden Kamuy`（非 `Golden Kamuy (2014)`）、order `11/volume/metadata`、`source=comicinfo`、`comicinfo_fields=[Series,Volume,Number,Count,Year,Writer,Manga]`；封面 first_page。31 本全部有 author/year/series/order。
* **Tokyo Ghoul**（145 works）：title = ComicInfo `<Title>`（`Capítulo 10` 等，**不再带 series 前缀**）；author `Sui Ishida`；language `es`；series `Tokyo Ghoul`；order `10/chapter/metadata`；tags 来自 `<Genre>`（`Horror`/`Seinen`/`Drama` → 各 145）；`publisher` 等进 `metadata_json`；`Year` 字段 ComicInfo 无 → year 为 null（见 residual）。**注意：ComicInfo Title 直接采用后，TOC/标题只显示 `Capítulo N`，不含 `Tokyo Ghoul` 前缀**（与 Luthesca 语义一致；属于声明值行为，可在 UI 用 series 上下文补足）。
* **Vagabond**（37）：`Vol. 01`（`[Caps. 001-010]` 已去）、author `Takehiko Inoue`、year `1998`、series `Vagabond`、order `1/volume/metadata`；`chapter_range` 记入 `metadata_json`。
* **Trigun / Trigun Maximum / Kenki**：Trigun 23（title `Ch. 0 - The "Demon" That Descended onto the Battlefield` 等 = ComicInfo Title；author `Yasuhiro Nightow`；year 1998? per-work ComicInfo Year；order `0/chapter/metadata`）；Trigun Maximum 11 CBR：title `Trigun Maximum - Volume 01`（fallback）、order 1..11/volume/filename、**封面来自 CBR 首图（unrar）**；Kenki 19：title `Ch. 0 - …`（ComicInfo Title）、author `NAGATSUKI Tappei`、year 2024、summary/tags。
* **GED**（222）：title = OPF `Capítulo 1..222`；author **NULL**（`Unknown` 过滤；`declared_series` 无/`folder_series`）；series `The Greatest Estate Developer`（cleaned folder；`(PT-BR)` 去掉）；order `1..222/chapter/filename`；`language=en`；cover 来自 EPUB manifest 首张 raster（webp）→ `cover_source=embedded`、`has_cover=true`、`word_count=0`；`sort_title` 按 series+数值 order（1 < 100）。**`series_source` 为 `folder`**（非 declared）。
* **doujinshi**（15）：12 本根级 → standalone（`series_id=null`）；3 本 `Sex…` → 同一 series `Sex with Your Otaku Friend is Mindblowing`（folder 清洗；`<Series>original</Series>` 被忽略，`series_source=folder`）；author `aoin`（12）/`alp`（3）；year 2023 等；tags 201 token（nhentai 成人标签，见下）；language：主 final 无（见 10.6），postfinal `en` 15/15；title = ComicInfo Title（release 风格全文）。
* **folder → series 清洗/改名样例**：`Blood on the Tracks (2020-2024) (Digital) (LuCaZ)` → **Blood on the Tracks**；`The Boxer (Digital) (YameteOnii-sama)` → **The Boxer**；`JoJo … Part 8_ JoJolion` → **JoJo no Kimyou na Bouken Part 8: JoJolion**；`Overlord (LN) - [Completo] _ Traduzido por PH` → **Overlord**；`Mushoku Tensei_ Jobless Reincarnation (LN) - [Completo] _ Traduzido por Tsundoku Traduções` → **Mushoku Tensei**（OPF `calibre:series` 多数派 21/26）；`Aportecaria` → **The Apothecary Diaries**（OPF 声明 14/14；基线为 `Aportecaria`）；`Konosuba` → **Konosuba: God's Blessing on This Wonderful World!**（13/15 多数派）；`RE: Zero` → **Re:Zero (Web Novel Edition)**（32/47 多数派）；`The Greatest Estate Developer (PT-BR)` → **The Greatest Estate Developer**；`Hells Paradise` → **Hells Paradise**（无声明，folder 原样；缺撇号 → 见 default identify）；`Trigun Maximum (CBR)` → **Trigun Maximum**；`Sex with…` 保留 folder 清洗名。80 组 folder 归组全部正确；`title_loose_match = 79/80`（唯一不 loose 的是 Aportecaria→The Apothecary Diaries，属声明的预期改名）。
* **系列声明一致性**：`series_declared` 359 works，匹配 343；差异 16 = doujinshi 15（`Series=original` 按规则忽略）+ 1 例 Novels 多卷声明变体。`folder_groups_declared_match = 10/11`（唯一 mismatch：`Sex…` 的 `original`，**有意忽略**）。
* **`Unknown` 过滤**：GED 222 本 creator=`Unknown` → `author=NULL`、`read_authors` 不再有 `Unknown`（基线 top author 222 消失）；`read_authors` 69 个全为真实作者；top：Sui Ishida 145、Takehiko Inoue 37、Tappei Nagatsuki 35、Satoru Noda 31、Rifujin na Magonote 26、Yasuhiro Nightow 23、NAGATSUKI Tappei 19、Maruyama Kugane 16（同一作者大小写/语序变体未合并，见 residual）。
* **语言**：stored `en` 297 / `es` 145 / `pt-BR` 74 / `pt` 30 / `en-US` 27 / 无 594（主 final）；declared `en` 312 / `es` 145 / `pt-BR` 74 / `pt` 30 / `en-US` 26 / 无 580。Tokyo Ghoul `es` 145 已入库；GED `en` 222 已入库；`init.html` 用 filename 回退 `en-US`（declared 无 → +1）。**主 final 缺 doujinshi `LanguageISO` 15 本**（postfinal 修复，见 10.6）。
* **好/坏 title 细节**：`The Boxer 001`（保留编号）、`Blood on the Tracks v01`、`JoJolion - Vol. 20`、`Vol. 100`、`Trigun Maximum - Volume 01`、`Mob Psycho 100 Vol 01`（PDF `/Info` 作者 `ONE`）、`Vinland Saga Vol.01`、`Chapter 001`、`c001: Dreams of Sound`（Bugle Call）、`Hell's Paradise Vol.01`、`Overlord - Volume 01 - O Rei Undead`（OPF，pt-BR 卷名）、`Re:Zero Ex: Volume 1`、`Mushoku Tensei: Jobless Reincarnation Vol. 1`、`The Apothecary Diaries: Volume 1`、`Konosuba: God's Blessing on This Wonderful World!, Vol. 1`。**`init.html` 标题从基线 `init` → `Arc 10: The Land of the Lion Kings | Witch Cult Translations`**（HTML 标题；`sources.title=filename` 记录；唯一无封面 work）。
* **PDF `/Info`**：46 PDF 中 **16 个有 `/Info`**（Mob Psycho 16：`/Title` + `/Author=ONE` 入库，`sources.author=pdf_info`）；Vinland 29 + Article 1 无 `/Info`（保持 fallback）；基线为 0/46。封面仍全部 page0（46/46）。

### 10.4 标题质量（noisy 启发式的最终解读）

`final/summary.json → titles`：suspicious 952/1167（81.6%；基线 1092）。**不能把 952 当错误率**：`by_reason` 中 `chapter_marker_in_title 527` + `volume_marker_in_title 369` = 896 次命中来自**合法的按卷/按章标题**（GED `Capítulo N` 222、Tokyo Ghoul `Capítulo N` 145、Vagabond `Vol. 01` 37、JOJO `Vol. N` 24、Vinland `Vol.01` 29、Boxer `001` 133、Centuria `Chapter 001` 110、Blood `v01` 17、Mob `Vol 01` 16、TrigunMax/JoJolion/Hells/Overlord 等）。**真正残留的 fallback/声明噪音**：
* 31 个 Golden Kamuy fallback：`Golden Kamuy - Satoru Noda - Vol. 11`（作者名留在标题里；lead 明确允许“保留”）；
* 15 个 doujinshi：title 为 ComicInfo 声明的 nhentai release 标题（`[Ringoya (Alp)] … [English] [WataTL & head empty] [Digital]`）——**声明值本身 noisy**，非回归；
* 69 个 `chapter_prefix` 类：`Ch. 0 - …`（Trigun 23、Kenki 19）、`cNNN: …`（Bugle Call 等）——前者是 ComicInfo Title（合法声明），后者是 fallback（`c001: Dreams of Sound` 可读，不视为错误）；
* `author_or_publisher_in_title 31` 即 Golden Kamuy 31；`brackets 53`/`release_words 21`/`release_tags 15`/`overlong 5` 主要来自 doujinshi 与少数 fallback。
* 结论：**声明 title 629/629 全采用；fallback 标题已按 §5.3 规则清洗；剩余“看起来 noisy”的标题绝大多数为按卷/按章标题或声明值本身**，不构成新的 fallback 缺陷；唯一可再改进的 fallback 残留是 Golden Kamuy 的 `- Author -` 段（是否剥离属命名策略，未硬判）。

### 10.5 系列、排序与 neighbors（含 1 个真实回归）

* 归组：80 folder 组 = 80 series 行（按库：Mangas 16、Novels 63、Doujinshi 1）；works_with_series 1152；standalone 15（12 根级 doujinshi + 2 Books + 1 Articles）；无 work 带 series 却判 standalone；单 work 系列 55（多为独立网文/单卷）、多 work 系列 25。
* **排序回归（重要，需修）**：`order_inversions = 253`，全部集中在 **The Bugle Call: Song of War（88 works）**；`series_with_inversions=1`、`library_order_differs=1`，其余 79 个系列 0 反序、`neighbor_mismatch 0/1047`。
  * 实际 API 顺序（`catalog.series → The Bugle Call`）：`c003.1: Volume 1 Extras`、`c019.1: Vol. 1`、`c013.1: Volume 4 Extras`、`c016.1: Volume 5 Extras`、`c017.1: Chapter 17.1 - Volume 6 {f}`、`c017: Chapter 17 - Volume 6 {f}` …（有序的 17..46），**然后才** `c001: Dreams of Sound`、`c002: …` …（无 order 的 c001–c016 落到 `c046` 之后）；extras 排到最前。
  * 原因：filename order 解析只认 `Volume/Vol/v`、`Chapter/Capítulo/Ch./Cap.` 关键词；`c001`–`c016` 这类 `cNNN` 前缀**不产生 order**（`metadata_json.series_order=null, series_order_source=none`，`sort_title` 为 `…|~c !011 …`，`~` 排在 `!` 之后 → 全部落到末尾）；而 `c017`–`c046` 文件名里含 `Chapter 17 - Volume 6` → 解析出 order（且 `Volume 6` 覆盖 `Chapter 17`，使 `c017.1` 与 `c017` 同 order=6，再按标题自然序把 17.1 排到 17 前）；`c003.1: Volume 1 Extras` 含 `Volume 1` → order=1 排最前。
  * 基线为何正确：基线 `sort_title` 是 `natural_key(title)`，`c001..c046` 自然序正确（extras 也紧跟 c003.1），所以这是**最终版引入的排序回归**（不是基线遗留）。
  * 建议修复：①filename order 解析器识别 `cNNN` / `cNNN.N`（`^c(\d{1,3})(?:\.(\d+))?`）为 chapter，并**优先于**标题中 `Volume N` 文本（`c017.1: Chapter 17.1 - Volume 6` → 17.1，`c017` → 17）；②extras 规则（`Extras` 或 `cNNN.1: Vol. N`）保持“末尾”分组（`c003.1: Volume 1 Extras` 不是 order=1 的正文，而是 c003 的附页；基线顺序是 c001,c002,c003,c003.1,c004…）；③修后重跑 `--report-only` 的 ordering 检查（当前脚本已能报出该回归）。`order_series_lex_fail=23` 与基线一致（23 个系列用字符串排序会错）；`neighbor_mismatch=0/1047`（neighbors 一致性按脚本口径通过；Bugle Call 的乱序由 inversion 指标捕获）。library 跨系列交错（`library_order_differs=1` 即 Bugle Call）不是归组错。
* 修复前**不要**把 Bugle Call 的 TOC/继续阅读顺序视为正确；其它 79 系列（含 GED 1<100、Tokyo Ghoul、Boxer、Vagabond、JoJo、RE:Zero、Konosuba 等）顺序与 neighbors 正确。

### 10.6 LanguageISO post-final 小补丁（Doujinshi-only 复扫）

主 final binary（22:39 `1b54c81f…`）不含 `LanguageISO` 回退：15 个 doujinshi 仅声明 `LanguageISO=en` → 主 final `language_works` 在 Doujinshi 为 0/15，总 language 573 / 声明匹配 572/587。metadata 在 22:47 构建加入 `<Language>` 缺失时回退 `<LanguageISO>`（trim+lowercase；`comicinfo_fields` 记实际元素名 `LanguageISO`；`sources.language=comicinfo`）。用 **`vundabar-server-postfinal`（`4bebe986…`；rev 3268521）** 对 **Doujinshi-only（15 works，全新临时 DB，spawn 模式）** 复扫（`.nix-state/literature-audit/doujinshi-postfinal/`；扫描 11.4 s / 审计 14.2 s / 0 errors / guard 0）：
* `language_works` **15/15**，声明匹配 **15/15**（stored `{en: 15}`，declared `{en: 15}`）；`comicinfo_fields` 含 `LanguageISO`；`sources.language=comicinfo`；`metadata_json.language=en`、`language_normalized=en`。
* 其它复验：author `aoin` 12 / `alp` 3、15/15 声明匹配；year 15/15；tags 201/201 token、15/15 works（97 distinct）；title 15/15 声明采用；series：`Sex…` 3 本成组 + 12 根级 standalone，`Series=original` 忽略（`folder_groups_declared_mismatch=1` 记为有意忽略）；cover 15/15；reader 1/1。
* **结论**：`LanguageISO` 修复有效且只影响 15 个 doujinshi 的 language（+ 若按全量重扫，总覆盖会从 573→588、声明匹配 572→587、stored `en` 297→312；本报告 §0 右列按主 final 记录，并在语言项注明 postfinal 修正）。preserve-check 的两个后续 binary（`10f22847…`、`c84dd00a…`）同样含该修复。

### 10.7 外部 Identify（最终）

样本同基线 33 个（27 个 `expect=match`、2 个 `uncertain`、4 个 `no_match`）；每样本 3 种查询：**clean**（人工构造干净 query，如 `Golden Kamuy`）、**default**（不传 q；服务端 series-aware：有 series 用 series 标题 + 作者/年份提示，否则清洗标题）、**stored**（传清洗后的存储标题，12 个原存储标题含噪音的样本）。共 78 次查询，`final/identify.json`；人工判定 78 条见 `final/manual-judgments.json`。

**自动指标**（`final/summary.json → identify`；分母 33）：

| 指标 | 基线 clean | 最终 clean | 基线 default | 最终 default | 基线 stored | 最终 stored |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 有候选（any） | 32/33 | **30/33** | 32/33 | **29/33** | 12/12 | 12/12 |
| top ≥ 0.78（above） | 30/33 | **26/33** | 22/33 | **25/33** | 4/12 | **3/12** |
| top ≥ 0.78 且领先 > 歧义线（above_ambiguity） | 4/33 | **0/33** | 4/33? | **0/33** | — | — |

**`above_ambiguity` 口径说明**：脚本按 `top ≥ 0.78 且 top − runner_up ≥ 0.08`（纯 margin，不含同题共识）；最终 clean/default 均为 **0/33**，因为跨 provider 同题重复候选（如 AniList 1.0 + MangaDex 0.9853 / MangaUpdates 1.0；`Golden Kamuy`、`The Boxer`、`Vinland` 等）让几乎所有正确 top 的 margin 都 < 0.08；基线 4/33 也并非“更可靠”（其中 apotecaria/doujin 是错的）。因此 **`above_ambiguity` 在最终版不是有效质量指标**；应看人工判定 + above 精确率 + auto-match `decide()`（含共识规则，§10.10）。`auto-match` 的保守歧义判定正是基于该 margin/共识逻辑。

**人工判定**（`manual-judgments.json` → `summary.identify.manual`）：

| 查询模式 | 判定数 | correct | wrong | ambiguous | below_threshold | no_candidate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clean（33） | 33 | **20** | 9 | 0 | 1 | 3 |
| default（33） | 33 | **20** | 9 | 0 | 0 | 4 |
| stored（12） | 12 | **4** | 7 | 0 | 1 | 0 |

**按 `expect=match`（27 个）看 top-1 正确率**：clean **19/27（70.4%）**（另 7 wrong、1 below）；default **19/27（70.4%）**（另 7 wrong、1 no_candidate）；**oracle（clean/default 取优）22/27（81.5%）**。基线：clean 18/27 correct + 5 wrong + 4 ambiguous（66.7% 正确、4 个不可用）；default 近似 clean（22 above 含 9 wrong/ambiguous 噪音）。

**above-threshold 精确率（正确 top / top≥0.78 数）**：基线 clean **19/30（63.3%）**；最终 clean **20/26（76.9%）**、default **20/25（80.0%）**。**expected no-match 假阳性（top≥0.78）**：基线 **2/4**（两个 doujinshi 0.86/0.87 误配）；最终 **0/4**（clean 与 default 均 0；doujinshi top 0.65/0.67/0.32/0.60 均低于阈值；guerra/capella/article 0 候选）。**stored 精确率**：基线 3/4（`100`→AniList `100` 1.0 误配）；最终 **4/4**（above 3 个全对；`Capítulo 100`→0.491 低于阈值，`100` 误配消失）。

**最终仍 wrong / 低分的具体用例（clean / default 取优后仍错 5 个 + 各模式差异）**：

| 样本 | 最终 clean top | 最终 default top | 正确条目/说明 | 归类 |
| --- | --- | --- | --- | --- |
| mushoku-tensei | AniList `Mushoku Tensei: Redundant Reincarnation` 0.8712（wrong；主 LN 85470 并列 0.8712 排第 6） | AniList `Mushoku Tensei: Jobless Oblige` 0.8875（wrong） | AniList 85470 `Mushoku Tensei: Jobless Reincarnation`（NOVEL，2014） | **包含式并列**：6 个 `Mushoku Tensei*` NOVEL 候选同分 0.8712，tie 按 provider_id/标题排序把 spin-off 排前；无“主条目”优先 |
| tbate | OpenLibrary `Beginning after the End`（John Henry Dam，1.0，wrong） | 同书 0.9315（wrong） | `Beginning after the End, Vol. 1 (comic)`（TurtleMe）1.0 排第 2/3 | **OpenLibrary 同名异书并列**：同 normalized title 1.0 不按作者消歧（提示作者 `Brandon Lee (TurtleMe)` 未压过无作者条目；Vol.1 条目带 TurtleMe 但 0.93?） |
| release-that-witch | OpenLibrary `Monique Release That Witch`（Monique Brooks，0.8327，wrong） | 同书 0.7848（wrong） | 无（AniList 只有 manhua，被 novel kind 过滤掉；OpenLibrary 无正解） | **provider 覆盖 + kind 过滤**：AniList 只有 manhua → 被 media-kind alignment 过滤；OpenLibrary 命中无关书且 >0.78 |
| deep-sea-embers | OpenLibrary `Deep Sea`（Annika Thor，0.87，wrong） | 同书 0.8387（wrong） | 无（OpenLibrary/AniList/RanobeDB 均无对应 novel 条目） | **provider 覆盖**：无正解；`Deep Sea` 被包含式 floor 抬高 |
| greatest-estate-developer | OpenLibrary `The greatest grid`（0.6675，below） | 同 0.6675（below） | AniList 140407 `The Greatest Estate Developer`（manhwa，MANGA）——**被 kind 过滤**（EPUB 在 Mangas → `kind=novel`，只查 novel 类 provider；AniList 仅返回 manhwa 条目 → 被 media-kind 过滤为 0 候选） | **kind 映射**：`work_kind_for("manga", epub)=novel`，GED 图片型 EPUB 实际是漫画；修法：EPUB 在 manga 库按 manga 分类，或按“图片型 EPUB/无文字章节”判 manga |
| shadow-slave | OpenLibrary `Shadow Slave`（D. I. Telbat，1.0，wrong） | OpenLibrary `Shadow Slave, Book 1`（Guiltythree，0.8239，**correct**） | `Shadow Slave, Book 1`（Guiltythree） | **OpenLibrary 同名异书并列**；default 用 author hint 修好 |
| apotecaria | OpenLibrary `Apotecaria de Santa Maria de Vallbona`（0.8712，wrong） | AniList `The Apothecary Diaries` 1.0（**correct**） | AniList 1.0 | **短查询 vs 长标题**（`Apotecaria` 与 `The Apothecary Diaries` 相似度仅 0.541）；default 用多数派 series 名修好 |
| overlord | AniList `Overlord` LN 1.0（**correct**；与 OpenLibrary 无关书 1.0 并列但 AniList 排前） | OpenLibrary `Overlord`（Max Hastings，0.9367，**wrong**）；AniList LN 85976 0.9347 排第 2 | AniList 85976 LN（Kugane Maruyama） | **作者序颠倒**：OPF 作者 `Maruyama Kugane` vs AniList `Kugane Maruyama` → author hint 没帮上 LN，反被无作者 OpenLibrary 书压过；default 不应比 clean 差 |
| hells-paradise | AniList `Hell's Paradise: Jigokuraku` 0.898（**correct**） | MangaUpdates `Paradise` 0.7265（wrong，below） | AniList 100994 | **series 名缺撇号**：folder `Hells Paradise` → default query `Hells Paradise`；`Hell's Paradise` 才命中（clean 正确） |
| re-zero | AniList `Re:ZERO -Starting Life in Another World-` 0.8712（**correct**，主 LN 85737） | **0 候选** | AniList 85737 | **series 名带版本后缀**：OPF 多数派 `Re:Zero (Web Novel Edition)` 作为 provider query 过于具体 → 4 家全 0；default 应回退/剥离括号后缀或用 clean 变体 |
| jojolion | AniList `JoJo's Bizarre Adventure: Part 8—JoJolion` 0.5782（correct 条目但 below） | MangaDex `JoJo no Kimyou na Bouken: Part 8 - JoJolion` 1.0（**correct**） | MangaDex | **短查询不在长标题中**：`JoJolion` 与英文长标题无包含关系 → 0.578；default 用 folder 全名修好 |
| doujin ×2 | MangaUpdates 相关/无关条目 0.65 / 0.673（below） | `Astriber` 0.323 / `The Unattainable Flower…` 0.596（below） | 无（预期 no-match） | **预期失败**：below 阈值，无害；基线 0.86 假阳性已消失 |
| guerra / capella / article | 0 候选 | 0 候选 | 无（预期 no-match） | **预期失败**：pt-BR 书名/同人/单篇文章；干净 0 候选，无假阳性 |

**各模式互有胜负（重要结论）**：default（无 q）**不是** clean 的超集——它修好 `jojolion`（0.578→1.0）、`shadow-slave`（Telbat→Guiltythree）、`apotecaria`（0.871→1.0），但弄坏 `hells-paradise`（0.898→0.726 below）、`overlord`（LN 1.0→Max Hastings 0.937）、`re-zero`（0.871→0 候选）；`mushoku`/`tbate`/`release`/`deep-sea`/`ged` 两者都错。**建议**：默认 query 规划应做变体回退（series 名 → 去括号后缀/去撇号/短名；top 无候选或 top<0.78 且 clean 标题不同时再试清洗标题），并保留 `query` 回显（已实现）让 UI/审计知道实际查了什么。

**providers 最终**（`identify.json → providers` 与 `provider_status`；6 家）：
* `anilist`：17 样本有候选 / 44 候选 / top1 15；**失败 2 次（clean 阶段）**：`anilist: http_status_429`（全部 5 次 429 见 `server.err`：clean 的 centuria、the-boxer，以及 default/stored）；**入 `failed_providers`、不计为错误**，候选由其余 provider 提供；`above` 判定仍成立（centuria/the-boxer 由 MangaDex 1.0 补上）。
* `mangadex`：13 / 35 / top1 3，0 失败；`mangaupdates`：17 / 101 / top1 2，0 失败；`openlibrary`：11 / 76 / top1 10，0 失败；`ranobedb`：7 / 19 / top1 0，0 失败（**修复后可用**：基线 33/33 次 404 → 最终 0 失败，novel 类候选 19 个，含 Konosuba/Re:Zero/Apothecary Diaries 条目）；`hardcover`：0 候选，**15 次 `missing_api_key`（ok=false，不计 failed）**——无 key 是预期；`provider_status` 逐查询列出 `{provider, candidates, ok, error?}`，`failed_providers` 只含真实失败（本次仅 AniList 429）。**6 家中 5 家可用**（4 家全功能 + RanobeDB；Hardcover 需 key）。
* **media-kind 过滤**：clean/default 查询只查与 work kind 匹配的 provider：manga → anilist/mangadex/mangaupdates；novel → anilist/ranobedb/openlibrary/hardcover；book → anilist/openlibrary/hardcover；comic（Books/Articles 的 PDF）→ anilist/mangadex/mangaupdates。显式 `provider:id`/URL 可越过（见 10.9）。效果：Overlord clean 现在 AniList 只返回 LN/相关（manga 85934 被过滤，LN 85976 排 top 1.0）；`Release That Witch`、`Deep Sea Embers` 的 manhua 条目被过滤后只剩 OpenLibrary 噪音（见 residual）。
* **stored 查询**：12 个原噪音存储标题；above 3/12（Vinland 1.0、Trigun Maximum 0.909、The Boxer 0.817）全正确；Konosuba 0.886（RanobeDB）正确；`Golden Kamuy - Satoru Noda - Vol. 11` → 0.631（dj）、`Vol. 01` → 0.603、`Capítulo 10` → 0.565、`JoJolion - Vol. 20` → 0.57、`c001: …` → 0.344、`Capítulo 100` → 0.491、`Blood on the Tracks v01` → 0.648、`Vol. 100` → 0.66 均 below；**baseline 的 `100`→AniList `100` 1.0 假接受消失**（GED 现在 `Capítulo 100` 0.491）。结论：**UI 不应把存储标题作为 q 发送**（应留空走 default），stored 路径仅在标题已真实干净时可用；default/clean 才是正路。
* **`identify` 响应**（原始键：`candidates`、`provider_status`、`providers_enabled`、`query`、`work_id`；`failed_providers` 仅在**非空**时出现，例如 AniList 429 的查询；`above_threshold`/`above_ambiguity` 由审计脚本用 `score`/margin 计算，不是服务端字段）：`query` 回显（clean/stored 原样；default 回显实际构造的 provider 查询，如 GED 的 `The Greatest Estate Developer`、`Golden Kamuy` 等）；`provider_status` 逐 provider 列 `{provider, candidates, ok, error?}`（Hardcover 无 key → `ok=false, error=missing_api_key`，不计 failed；AniList 429 → `ok=false, error=http_status_429`，计入 `failed_providers`）；候选含 `format_hint`（统一小写：`MANGA`/`manga`/`NOVEL`/`novel`/`ONE_SHOT`/`book` 等，视 provider 而定）、`authors` 数组（apply 会写入）、`cover_url`。`identify.json → failed` 列由 `failed_providers` + 日志失败行合并得出。

### 10.8 特殊查询（magic；11 个用例，`final/magic.json`）

| 用例 | 查询 | 结果 | 判定 |
| --- | --- | --- | --- |
| provider:id (AniList) | `anilist:30642` | 1 候选 `anilist:Vinland Saga` 1.0 | ✅ 精确直查 |
| provider URL (AniList) | `https://anilist.co/manga/30642` | 1 候选 `anilist:Vinland Saga` 1.0 | ✅ |
| provider:id (OpenLibrary) | `openlibrary:OL893414W` | 1 候选 `openlibrary:Dune` 1.0 | ✅ |
| ISBN（book 类 work：guerra #3） | `isbn:978-0-441-17271-9` | 1 候选 `openlibrary:Dune` 1.0 | ✅（基线：命中但 score=0） |
| ISBN（manga 类 work：vagabond） | `isbn:978-0-441-17271-9` | 0 候选；`provider_status` 仅 anilist/mangadex/mangaupdates（均无 ISBN 能力） | ⚠️ 预期：kind 过滤后无 ISBN-capable provider；**非 bug**，但 UI 对 manga 类 work 的 ISBN 查询应提示“需切到 book/novel 类 provider 或显式指定 openlibrary” |
| title - author（提示式） | `Vagabond - Takehiko Inoue` | 5 候选，top `anilist:Vagabond` **1.0** | ✅（基线：AniList 掉出 0.82） |
| title - author（提示式） | `Golden Kamuy - Satoru Noda` | 5 候选，top `anilist:Golden Kamuy` **1.0** | ✅ |
| title (year hint) | `Vagabond (1998)` | 5 候选，top `anilist:Vagabond` 1.0 | ✅（年份提示不降召回） |
| title + author（plain） | `Vagabond Takehiko Inoue` | 5 候选，top `mangaupdates:Vagabond` **0.727**（<0.78） | ⚠️ 未解析为作者提示；plain 形式仍弱（建议 UI 用 ` - ` / ` by `） |
| title + author（plain） | `Golden Kamuy Satoru Noda` | 5 候选，top `mangaupdates:Golden Kamuy dj - Datura` 0.752（<0.78） | ⚠️ 同上 |
| pt-BR 书名 - 作者 | `A guerra dos chips - Chris Miller` | 4 候选，top `openlibrary:Le avventure di Pinocchio` 0.45（below） | 预期失败（pt-BR 无条目；无假阳性） |

* `anilist:30642`、URL、`openlibrary:OL893414W` 均为 **1 候选、1.0**；ISBN 直查在 book/novel 类 work 上 1.0；`[alid-30642]` bracket 形式由解析器支持（未单列；同 ID 直查路径）。
* provider 失败/429 记录：`magic.json → tests[].failed` 与 `identify.json → provider_status`；`ISBN on manga-kind` 的 0 候选 `failed=[]`（不是失败，是无能力 provider）。

### 10.9 Apply → queue → approve/reject（最终）

`final/apply.json`；4 步与基线同角色，但 **payload 现带 `authors`**（候选 authors 非空时）→ 实际写入 `read_work_authors`：

| 步骤 | work | apply 状态 | 结果 | 核对 |
| --- | --- | --- | --- | --- |
| approveManga（Vinland #1139） | Vinland Saga | 200 → queue → approve | title `Vinland Saga`（changed=true）、year 2005、overview 更新、authors `[] → ['Makoto Yukimura', 'Scott Brown']`（**author_changed=true**；`read_works.author="Makoto Yukimura, Scott Brown"`）、tags 不变（候选 tags 空，`[]`）、外部封面 AniList **54,599 B jpeg**（`cover_source=external`）、palette 改变、`metadata_source=anilist` | ✅ 含 authors 写入（基线 0） |
| approveNovel（Konosuba #40） | Konosuba | 200 → approve | title `Konosuba`（changed=true）、作者 `暁なつめ`、外部封面 OpenLibrary **23,904 B**、`metadata_source=openlibrary`、`sources`/`comicinfo_fields` 等文件键与 `metadata_source` 合并（`metadata_json` 保留 `series_source` 等） | ✅ |
| ssrfTest（Vagabond #1102） | Vagabond | 200 → approve，`cover_url=http://127.0.0.1:1/ssrf-test-cover.jpg` | SSRF 拦截 + `metadata.cover` warning（`activity` 记录）；其余 metadata（title `Vagabond`、overview、year、authors `Takehiko Inoue, Eiji Yoshikawa`、tags `Action/Adventure`）仍应用；`metadata_source=anilist`；`cover_source` 保持 `first_page`（外部封面未落盘，回退原封面）；palette 不变 | ✅ 安全拦截且不阻断元数据；外部封面失败不破坏旧封面 |
| reject（doujin #7） | doujin-nhentai-234744 | 200 → queue → reject | work 完全不变（title/author/tags/cover/metadata 同 before；queue rejected；pending 0） | ✅ |

* 最终队列：pending 0（apply 后 / reject 后 / review dismiss 后均核）；`metadata_source` + `provider_id` + `identified_at` 写入；`metadata_json` 的 `source`/`sources`/`comicinfo_fields`/`series_order`/`cover_source` 与外部 metadata 合并保留；`cover_source=external` 时 `has_cover=true`。
* 基线对比：approve 3（title changed 3、external cover ok 2、SSRF 拦截 1）+ reject 1 不变；**新增**：authors 实际写入（基线 `author_changed=false`）、外部封面 `cover_source=external` 与元数据合并、`metadata_source` 置位、SSRF 仍有 `metadata.cover` warning 且保留旧封面。`apply` 发生顺序在 identify/groundtruth/catalog 采集之后：`catalog.json`/`db.json` 的覆盖率是 apply 前状态；apply 变更只体现在 `apply.json` 与 review 的 before/after（已在 §7 说明）。
* **author 格式**：多作者合并为 `A, B`（`read_works.author`），同时 `read_work_authors` 拆分（apply 后 `authors_rows` 核验）；`read_authors` 69→?（apply 新增 Scott Brown/Eiji Yoshikawa/暁なつめ 等）。

### 10.10 review / locks / auto-match / dismiss / 重扫保留（最终）

`final/review.json`（与 `final/apply.json` 同一 DB 顺序执行；`final/review.json → activity` 记录全部请求）：

* **locks**：`PATCH /admin/metadata/locks {work_ids:[925], locked:true}` → 200；`GET locks` 含 925；DB `metadata_json.do_not_match=true`；`POST /admin/metadata/match {work_id:925}` → **409**（无 eligible work；`locked_work_ineligible=true`）；`PATCH … locked:false` → locks 清空、DB 无 `do_not_match`；之后可被选中（`unlocked_clean=true`）。锁后重扫保留：`lock_persisted_after_rescan=true`（见 preserve-check 的强制重提取场景）。
* **auto-match（手动 `POST /admin/metadata/match`，3 个 job）**：**matched 0 / skipped 3 / failed 0**；`auto_match_counts` = `{attempts:0, matched:0, skipped:3, errors:0}`。
  * `match-existing-metadata`（golden-kamuy #286，调用方传 `work_id`）：`matched 0, skipped 1`；title/author/overview 不变、`metadata_source` 仍 null、`auto_matched=false`。**原因**：default 查询 top AniList `Golden Kamuy` 1.0，但 MangaDex 同时返回 `Golden Kamuy` 0.9853 与 `Golden Kamuy (Official Colored)` 0.9393；`decide()` 见 0.9393 ≥ best−0.08 且 normalized title 不同 → Ambiguous → 跳过（保守），并未走 AutoAccept。**期望的 matched 未发生**；属 auto-match 判定策略过严（见 §11 建议：若 best title 是候选标题的前缀/变体（Official Colored/Ex/Sequel）应视为同题共识，或对“同 provider 不同版本”降权）。
  * `fill-missing-fields`（the-boxer #480）：`matched 0, skipped 1`；未补 author/overview/year、未换封面。**原因**：top MangaDex `The Boxer` 1.0；MangaUpdates 返回 `The Boxer` 1.0（同 normalized title → 共识 OK）但同时返回 `Boxer (KAMIYA Minoru)` 1.0 与 `Boxer` 1.0（不同 normalized title 且分数 = best）→ 判 Ambiguous；且该次 AniList 返回 429（缺候选）。**期望的 matched 未发生**；同属策略/歧义判定问题（`Boxer` 是常见词，建议对“候选标题被 best 包含/包含 best 但不是 best 同题”的情况用作者/年份/格式提示消歧，或对 MangaUpdates 低结构化条目降权）。
  * `skip-ambiguous`（deep-sea-embers #36）：`matched 0, skipped 1`；未写库（符合预期：top OpenLibrary `Deep Sea` 0.87，runner-up `Deep Sea`/`Deep Sea Embers` 差异 <0.08 → 歧义跳过；即使 AutoAccept 也会因无正解而错；未自动接受 ✅）。
  * **auto_matched 计数**：3 个 job 全部 skipped → `auto_matched*` 键 **0 个 work** 写入；`review.auto_match[].diff.auto_matched=false`。`metadata_json` 未出现 `auto_matched/auto_matched_provider/auto_matched_provider_id/auto_matched_score/auto_matched_title/auto_matched_query`（只有 apply 的外部元数据键）。**auto-match 端到端未在真实库上产生任何自动匹配**；策略未出现“错配写入库”的风险（安全侧✅），但召回为 0（功能侧需调策略）。
  * job 语义：`POST /admin/metadata/match` 200 返回 `job_id`（`metadata-match-<uuid>`），`GET /admin/metadata/match/{job_id}` 轮询到终态（matched/skipped/failed 计数 + per-work 明细，`final/review.json → auto_match[].jobs`）；`work_id` 指定时只选该 work；无 `work_id` 时按 library/limit 选候选（≤100/次），逐 work 处理；已有 external metadata / locked / 已有 author 等按规则跳过。无 per-provider 限速/队列持久化（见 §12）。
* **review alias / dismiss**：对 `centuria`（#141）调用 `POST /works/141/identify/apply`（候选 `mangadex:Centuria` 1.0，带 authors）→ 200、queue pending=1；`GET /admin/metadata/review` 0→1、`GET /admin/metadata/review/141` 1 项；`POST /admin/metadata/review/141/dismiss` → 200、pending=0、work 未变（title/author/tags/cover/metadata 同 before）；`GET /admin/metadata/review/141` 空。`review_alias` 全通过（`apply_status 200 / pending_after_apply 1 / dismiss_status 200 / pending_after_dismiss 0 / work_unchanged true`）。
* **warm rescan 保留**：触发 `/admin/scan {}`（5 库，4.0 s）→ 5 库 `items_updated=0 / items_skipped=1167`；**5/5 保留工作**（vinland-saga、konosuba、vagabond、golden-kamuy、the-boxer）：detail 前后一致、artwork sha256 一致（Vinland/Konosuba 外部封面字节不变；Vagabond 为 first_page 旧封面；golden-kamuy/the-boxer 未 apply 无变化）、`metadata_source` 保留（anilist/openlibrary/anilist；未 apply 的为 null）、`auto_matched` 保留 false、`cover_source` 保留（external/first_page）、`metadata_json` 持久键缺失/变更 = 0（`persistent_keys_missing_or_changed: []`）。**限制**：warm rescan 对未变文件 stat-gate 全 skip，未触发 Update 合并路径；真正的“Update 合并/外部封面保留”由 10.11 的强制重提取 preserve-check 覆盖（22:53 与 22:57 binary 均 PASS）。
* **`review.activity` / `review.availability`**：`GET/PATCH locks` 200、`GET review` 200、`POST match` 可达；`review.duration_s` 约 3.7 s（3 个 auto-match job × ~1.5 s + rescan 4.0 s 不含在内？实际 `rescan.wall_ms=4020`）。

### 10.11 外部元数据 / 封面 / 锁 跨“强制重提取”保留（preserve-check，22:53 与 22:57 binary）

`scripts/metadata-audit.mjs --preserve-check`（新模块 `scripts/lib/metadata-preserve.mjs`）：在**全新临时 DB、仅 Doujinshi（15 works）** 的 throwaway server 上：①对 #9 apply 外部元数据 + 外部封面（OpenLibrary 23,904 B）+ authors + tags；②对 #8 加锁并验证 `POST match` → 409；③**删除 #9 在临时 media.db 的可重建缓存 `archive_entries`** 以迫使 `needs_cache_refresh` 走 `Action::Update`（warm rescan 的 stat-gate 永远跳过；这是不碰 literature 文件而触发真实重提取的唯一途径），重扫；④核对后解锁。产物：`preserve-check/`（`10f22847…`，22:53 build，18 s）与 `preserve-check-final/`（`c84dd00a…`，22:57 FINAL，16 s）**均 PASS**（`all_ok=true`，全部布尔断言 true）：

* apply：title/author/year/overview/tags 写入；`authors_rows=['Test Author','Second Author']`；外部封面 `200/23,904 B`、`cover_source=external`、`metadata_source=anilist`、`apply_cover_changed=true`（原 first_page 封面字节不同）。
* lock：`do_not_match=true`；locked work `POST match` → **409**；`lock_persisted_in_db=true`。
* 强制重提取（`dropped archive_entries: before>0 → after 0`；rescan `updated=1 / skipped=14 / errors=0`，706 ms）：`cover_preserved_after_rescan=true`（sha 相同、200）、`cover_still_external_after_rescan=true`、`metadata_preserved_after_rescan=true`（title/author/overview/year/tags/metadata_source 全同）、`authors_preserved_after_rescan=true`、`palette_preserved_after_rescan=true`、`metadata_json_merged=true`（`metadata_source=anilist`、`provider_id=30642`、`cover_source=external`）、`metadata_json_file_keys_kept=true`（`source`/`sources`/`comicinfo_fields`/`cover_source`/`series_order`/`language_normalized`，`sources.title=comicinfo`）、`metadata_json_values_match=true`、`archive_entries_rebuilt=true`；`lock_persisted_after_rescan=true`（#8 未变但锁仍在）；`unlock_ok=true`。
* **结论**：22:57 FINAL（及 22:53 build）在真实 Update 重提取路径上保留外部元数据/外部封面/调色板/字段锁，且文件缓存（archive entries）被重建；22:39 主 final 无此修复（且 warm 重扫不触发 Update），因此该场景只在 preserve-check 中验证，不在主 final 的 warm rescan 中。**说明**：metadata 称 22:53 与 22:57 的差异包含 `purge_work_content_keep_cover` 修复，但我的强制重提取用例在 22:53 build 上已通过（封面保留 + external）；两次均 PASS，以 22:57 FINAL 为准记录；若 22:53 仍有未覆盖的 purge 场景，以 22:57 为最终保证。

### 10.12 只读 guard（最终）

`final/guards.json`：marker 22:41:37（冷扫前）→ 冷扫后手工 `find /home/rplakama/Projects/litelature-dir -xdev -newer /tmp/vundabar-lit-final/guard-marker -print | wc -l` = **0**；脚本 attach 内 after-scan = 0、after-all-phases = 0；`doujinshi-postfinal`、`preserve-check*` 各自 marker 亦 0。literature 文件数 6060 不变（inventory 前后一致）；全流程（冷扫、热扫、catalog/reader、apply、review、rescan、强制重提取仅操作临时 DB 与临时 cache）**0 写入**。

### 10.13 关键结论（最终）

1. **摄取侧修复基本到位**：ComicInfo 全字段（CBZ；CBR 无 ComicInfo）、OPF（含 calibre series/publisher/subjects/tags、首图封面 fallback）、PDF `/Info`、folder 清洗 + 60% 多数派、filename order（Vol/Chapter/纯数字/GED）、`Unknown` 过滤、doujinshi `Series=original` 忽略、`LanguageISO`（postfinal）均实测生效；覆盖率全面提升（author +64、tags +201、language +145、year +125、overview +42、cover +227、声明 title 629/629），并保留 `metadata_json` 来源键、authors 写入、外部封面/元数据合并与 SSRF 拦截。**主 final 的 gap 只有 doujinshi LanguageISO 15 本（postfinal 已补）**。
2. **排序有 1 个真实回归（post-final 已修并验证，§10.14；主 final 数据仍为 253）**：The Bugle Call 88 works 的系列顺序错乱（253 inversions；`cNNN` 前缀未解析 + extras 含 Volume 被排前 + `c001–c016` 落尾）；其它 79 系列 0 反序、neighbors 一致。post-fix binary（`9ba71bfc…`）在 88-work 临时库：inversions 0、extras 紧跟对应章、`series_order` 1..46（`c003.1=3.1` 等）全 chapter/filename。
3. **Identify 有改善但未“大幅减少”错误**（GED 的 kind 过滤问题在 post-final 已用 NOVEL→MANGA/ONE_SHOT 回退修复并验证：单文件库 default/clean top `anilist:140407` 1.0，§10.14；主 final 数据仍为 OpenLibrary 0.6675）：above-threshold 精确率 63%→77–80%，expected-no-match 假阳性 2→0，stored `100` 假接受消除，magic 直查/提示式/ISBN(book) 生效，RanobeDB 恢复、AniList 429 可观测；但 top-1 正确率（expected-match）仅 19/27 clean、19/27 default（oracle 22/27），错误集中在 OpenLibrary 同名异书并列、AniList 续作包含并列、kind 映射（GED EPUB→novel）、AniList 429/无 novel 条目（Release That Witch、Deep Sea Embers）、作者序/括号后缀（Overlord default、RE:Zero default、Hells Paradise default）。**auto-match 3/3 保守跳过**（golden-kamuy/the-boxer 因高分“变体/常见词”候选被当歧义；deep-sea 正确跳过），因此真实库上 `auto_matched` 写入为 0（无错配，也无收益）。
4. **locks/dismiss/review/重扫保留**：locks 409、dismiss 后 work 不变、warm rescan 5/5 保留；强制重提取 preserve-check 在 22:57 FINAL 上全 PASS。
5. **只读 guard 全程 0 写入**；数据 5.06 GB / cache 649 MB；冷扫 994 s（含新提取成本与同机 IO 争用，不作干净基准）而热扫 4.5 s。

### 10.14 post-final 修复与 addendum 验证（Bugle Call 排序、GED identify）

**背景**：主 final 暴露两个真实缺陷——① The Bugle Call 253 inversions（§10.5）；② GED identify 因 `EPUB→novel` kind 映射被 kind 过滤，AniList manhwa 0 候选、OpenLibrary 0.6675（§10.7）。lead 安排 metadata 在 post-final 修复（`cNNN[.N]` 前缀优先于 Volume 文本；novel kind 先查 NOVEL 0 候选时回退 MANGA/ONE_SHOT），我按 lead 的 addendum 计划做**定向小库验证**：只**读取** literature（把 88 个 Bugle Call CBZ 与 1 个 GED `100.epub` 复制到 `/tmp` 临时 root；源目录**未写**），用 post-fix binary 扫描临时小库并核对顺序/identify。复现命令：`node scripts/metadata-audit.mjs --addendum-check --server-bin <post-fix binary> --output-dir .nix-state/literature-audit`（新模块 `scripts/lib/metadata-addendum.mjs`）。

**所用 binary**：`bin/vundabar-server-postfix-9ba71bfc`，sha256 `9ba71bfcf57141b8dfaae82b28162cfa350a9bb20867f9bfbc976ff8c28804dd`，构建时间 **23:16:14**（源路径 mtime；快照复制于 23:18:06，`addendum.json → binary.mtime` 是复制时刻），`/api/v1/meta git_rev = 3268521`（构建时 HEAD `2d00d417` + 工作区 post-fix 改动）。
> **binary 说明（metadata 已确认）**：`9ba71bfc…`（23:16:14）**已包含全部行为修复**（`fallback.rs::leading_c_chapter`、AniList novel→MANGA/ONE_SHOT 回退、`matcher_score.rs` `media_fallback` 免罚、`read_identify.rs` 字段）；23:16 之后 metadata 只做 test-only 修改（Bugle Call 测试里 17.5 期望值、matcher literal）、`cargo fmt` 与 `docs/metadata-review.md`。**同一行为代码的最终重建 = `0622944b8e259b2d667a07b09acf7b423131c536621bf232182a1a0e2cb749b4`（23:19:19）**，已快照为 `bin/vundabar-server-final-tree-0622944b`；23:18:50 的 `515be739…` 是并发构建产物（忽略）。**§10.14 的 PASS 结论对应 `9ba71bfc…`（含两修复的实测）**；最终树 rebuild `0622944b…` 行为一致、未单独重跑 addendum（metadata 确认非测试行为代码自 23:16 起未变）；`addendum.json → binary` 记录实际所用 sha/mtime（mtime 为快照复制时刻 23:18:06，构建时间 23:16:14）。

**① Bugle Call 顺序（PASS）**：临时库 `Bugle Call`（kind=manga，root=`/tmp/bugle-verify`，其下 `The Bugle Call: Song of War/` 88 CBZ；5 个 loose jpg 目录未复制；扫描 38.8 s / 88 created / 0 errors）。取 `/api/v1/read/libraries/{id}/works?sort=title&order=asc` 全部 88 标题（`bugle-postfix/order.json`）：
* **inversions = 0**（按 `^c(\d+)(?:\.(\d+))?` 解析的 c-prefix 数值序检查；`order_ok=true`）。
* 前 8 个：`c001: Dreams of Sound`、`c002: The Two Great Spires`、`c003: March`、`c003: Marching`、`c003.1`、`c003.1: Volume 1 Extras`、`c004`?（见 `order.json`；`c003` 的两个同名章与 c003.1 两本在 c004 前）；末 4 个到 `c046`。**extras 紧跟对应章**：`3.1@4,5`、`7.1@14`、`10.1@21`、`13.1@28`、`16.1@32`、`17.1@35`、`17.5@36,37`、`19.1@42`、`23.1@51`、`26.1@58`、`29.1@65`、`32.1@69`、`35.1@73`、`38.1@77`、`41.1@81`、`44.1@85`（`c003` 后是 3.1 两本、`c013` 后 13.1、`c017` 后 17.1/17.5、`c019` 后 19.1、`c023` 后 23.1 …）；无 `c001–c016` 落到 `c046` 之后的错位，无 extras 排最前。
* DB `metadata_json`（`bugle-postfix/report.json → checks.db_orders`）：`c001=1/chapter/filename`、`c003=3/chapter`、`c003.1=3.1/chapter`、`c006=6`、`c013.1=13.1`、`c016.1=16.1`、`c017=17`、`c017.1=17.1`、`c019.1=19.1`、`c023.1=23.1`、`c046=46`，全部 `series_order_kind=chapter`、`source=filename`（`c003.1: Volume 1 Extras` 不再被 `Volume 1` 抢成 volume=1；`c017.1: Chapter 17.1 - Volume 6` → 17.1 而非 6）。`db_orders_ok=true`、`bonus_positions_ok=true`。
* 其余 79 个系列不受影响（主 final 已 0 反序；修复只在 c-prefix 解析与回退顺序，未改其它命名解析）。

**② GED identify（PASS）**：临时库 `GED Verify`（kind=manga，root=`/tmp/ged-verify`，其下 `The Greatest Estate Developer (PT-BR)/100.epub` 单文件；扫描 1.5 s / 1 created / 0 errors）。`ged-postfix/work.json`：title **`Capítulo 100`**、author **NULL**（`Unknown` 过滤）、series **`The Greatest Estate Developer`**（cleaned folder）、order `100/chapter/filename`、cover `embedded`（webp 首图）、`sources`/`series_source=folder` 正常。`GET /api/v1/read/works/{id}/identify`：
* **default（不带 q）**：`query = "The Greatest Estate Developer"`；`provider_status = [anilist: {candidates:1, ok:true}, ranobedb: {0, ok:true}, openlibrary: {10, ok:true}, hardcover: {0, ok:false, error:"missing_api_key"}]`；候选 top = **`anilist:140407 The Greatest Estate Developer`，score 1.0**（`format_hint=manga`、year 2021、authors `Hyeon-Min Lee, Baek-Gyeong Mun`、cover_url 有）；第 2 名 OpenLibrary `The greatest grid` 0.6675（<0.78）。→ NOVEL 0 候选时回退 MANGA/ONE_SHOT 生效，AniList manhwa 进入候选并 1.0。
* **clean `q=The Greatest Estate Developer`**：结果同 default（top AniList 1.0；`provider_status` 同上；`query` 回显 `"The Greatest Estate Developer"`）。
* 结论：GED clean/default 的 top 现为正确作品 1.0（主 final 为 OpenLibrary 0.6675）；`stored`（`Capítulo 100`）本次未测（预期 0.49 的 stored 噪音问题不因该回退改变；UI 应走 default）。

**③ 说明与影响范围**：主 final（`final/`）仍保留修复前数据（Bugle Call 253 inversions、GED OpenLibrary 0.6675、`doujinshi language 0/15`）；**未重跑全量**（冷扫 ~17 min；两修复仅影响 1 个系列排序（88 works）与 GED 222 works 的 identify；其余 79 系列排序、全部 1167 works 的摄取、其它 31 个 identify 样本不受影响）。若随后做全量重扫，预期：`order_inversions 0`、`mean` 无变化、GED clean/default top AniList 1.0（above）、`series_with_inversions 0`；GED 在 auto-match 中会进入候选（但 golden-kamuy/the-boxer 的 auto-match 歧义策略问题不受此修复影响，仍需按 §11 调整）。**未验证**：88 CBZ 在真实库（945 works 上下文）中的顺序与临时小库一致（临时库 root 下只有该系列 → series 解析同 `The Bugle Call: Song of War`；DB 显示 `series_title` 与主 final 相同、order 相同；差异仅是库级排序上下文，已由 `works?sort=title` 验证）；`c003.1: Volume 1 Extras` 的 `series_order` 现为 3.1（不再 volume=1），若未来 UI 想区分“正文 vs extras”仍可看标题/`chapter_range`（当前 `metadata_json.chapter_range` 对 c 前缀为 null；属可选增强）。

**产物**：`.nix-state/literature-audit/bugle-postfix/{order.json, report.json, server.err}`、`ged-postfix/{work.json, identify-default.json, identify-clean.json, report.json, server.err}`、`addendum.json`、`addendum.log`。来源 literature 仅被 `cp -a` 读取；临时 root 在 `/tmp`，默认清理（`--keep-tmp` 可保留）。

---

## 11. 缺口与建议（按“预期/可改进/非缺陷”归类）

### 11.1 按性质分类

**A. 预期失败 / 非缺陷（不应记作 bug，无需修）**

| 项 | 证据 | 说明 |
| --- | --- | --- |
| Doujinshi 无外部 entry | 2 个 nhentai 样本：final clean top 0.65 / 0.67（below），default 0.32 / 0.60（below）；expected-no-match above=0 | 公开 provider 无 nhentai 同人志条目；基线 0.86 假阳性已消失；below 阈值无害 |
| pt-BR 书名无条目（`A guerra dos chips`、`Capella` 同人、`Apotecaria` 原名） | 0 候选（pt-BR 书名）；`Apotecaria` clean 0.871 误中 OpenLibrary 同名西语古籍，default（多数派 `The Apothecary Diaries`）AniList 1.0 正确 | 公开 provider 以英/日文为主；pt-BR 译名天然难；`Apotecaria` 已由 majority 修复 |
| 单篇 PDF 文章（`HighQualitySoftwareEnginnering`） | 0 候选（kind=comic → anilist/mangadex/mangaupdates）；无 author/year/overview；有 page0 封面 | 学术文章不在漫画/书 provider；预期 no-match |
| GED `Unknown` 作者 | GED 222 全部 NULL；`read_authors` 无 `Unknown`；author_declared 477 vs matches 255 | 声明值本身是占位符；按规则过滤是正确行为；GED author 保持空（不影响 identify，除非 kind 修正） |
| nhentai `Tags` 进入 `read_tags`/facets | 15 doujinshi、201 tokens、97 distinct（`full color` 12、`big breasts` 10、`sole female` 9…）；`@tag` 可查；`read_tags` 130 中约 97 来自 nhentai | **声明值行为**：ComicInfo `<Tags>`（nhentai 映射为 tag 列表）与 Luthesca `<Tags>` 语义一致，未做内容过滤；**产品决策**：若不想在公共 facets/搜索暴露成人标签，应加“标签白名单/NSFW 分区/库级过滤”，而不是改摄取语义；当前如实记录 |
| 8 本 `Sex…` 等 doujinshi 的 `Series=original` | `series_declared=15`，`series_matches_declared=0`；`folder_groups_declared_mismatch=[{folder: Sex…, declared: original}]` | fandom 声明按规则忽略；保留 folder 清洗名 `Sex with Your Otaku Friend is Mindblowing`；3 本同组 + 12 根级 standalone；有意行为（不是 mismatch bug） |
| `Hells Paradise` 无撇号、`Golden Kamuy` 标题带作者、doujinshi release 标题 | 见 §10.3/§10.4 | folder/声明原样或声明值本身 noisy；不硬判清洗策略 |
| `ComicInfo <Title>` 为 `Capítulo N`（Tokyo Ghoul / GED） | 145 + 222 works 标题无系列前缀；order/series 正确 | 声明值行为（Luthesca 语义：title = declared title）；UI 可用 series 上下文；若产品要求“系列短名 + 卷号”属显示层策略 |
| 封面缺失仅 `init.html` | cover 1166/1166（唯一 none）；reader cover 12/13 | HTML 单文件无内嵌图/无 sibling 封面；标题已从 `init`→`Arc 10: …`；属格式限制（可加“HTML 首图/og:image”属增强） |
| PDF 无 `/Info` 的 30 本 | Vinland 29 + Article 1；46 PDF 中 16 有 `/Info`（Mob Psycho） | 文件本身无 `/Info`（基线 0/46 同结论）；封面 page0 正常 |
| 冷扫变慢 | 628→994 s；见 10.2 归因（GED 首图封面 + ComicInfo + 同机 IO/负载；非隔离基准） | 不作性能回归结论；热扫 4.5 s 不退化；建议在安静机器上做一次隔离冷扫基准再下结论 |

**B. 可修残留（按优先级；均为“非预期、可定位、有明确修法”）**

| 优先级 | 项 | 证据 | 建议修法（给 metadata） |
| --- | --- | --- | --- |
| **P0** | **The Bugle Call 排序回归**（✅ **post-final 已修并验证**，§10.14：inversions 0） | 253 inversions（88 works）；c001–c016 落 c046 之后、extras 排最前；`series_order=none` 对 c001–c016；基线正确 | fallback filename order 增加 `^c(\d{1,3})(?:\.(\d+))?`（`cNNN`/`cNNN.N` → chapter；优先于标题内 `Volume N` 文本）；extras（`Extras`/`cNNN.1: Vol. N`）按“附页/末尾”规则；修后 `--report-only` 复跑 ordering。**post-fix 验证（`9ba71bfc…`）**：c001..c046 顺序正确、c003.1/c013.1/c016.1/c017.1/c017.5/c019.1/c023.1… 紧跟对应章、`series_order` 1..46 全 chapter/filename、inversions 0；未在全量 1167 库重扫（仅 88 works 临时小库） |
| **P0** | **auto-match 策略过严 → 0/3 matched（golden-kamuy/the-boxer）** | golden-kamuy：top 1.0 + `Official Colored` 0.9393（≥best−0.08 且标题不同）→ Ambiguous；the-boxer：top MangaDex 1.0 + MangaUpdates `Boxer (KAMIYA Minoru)`/`Boxer` 1.0（不同 normalized title）→ Ambiguous | ①共识判定：若候选 normalized title 以 best 为前缀（`Golden Kamuy (Official Colored)`、`… Vol. N`、`… Ex`）或 best 是候选前缀且作者/年份一致 → 视为同题变体（不破坏共识）；②对“短/常见词”候选（`Boxer`、`Paradise`、`100`）要求 author/year/format 提示匹配或降权；③`work_id` 指定时若 top 1.0 且作者匹配可按 AutoAccept 处理；④补真实库回归用例（golden-kamuy、the-boxer、deep-sea-embers 必须分别 matched/skip）；修后重跑 `review.auto_match` 期望 ≥2 matched 且 deep-sea 仍 skip、无错配 |
| **P1** | **`work_kind_for("manga", epub)` = novel → GED 被 kind 过滤**（✅ **post-final 已加 MANGA/ONE_SHOT 回退并验证**，§10.14：default/clean top AniList 140407 1.0） | GED 222（图片型 EPUB 放在 Mangas）→ kind=novel；identify 只查 novel provider；AniList 仅 manhua（MANGA）→ 被过滤为 0 候选；OpenLibrary top 0.667 below；default 同样；stored 0.491 | ①EPUB 在 manga 库映射 `kind=manga`（或按“无文字/纯图章节的 EPUB → manga”判定）；②或用 library.kind 覆盖 format 推断；③**已实现**：NOVEL 0 候选时回退 MANGA/ONE_SHOT；**验证**：GED `100.epub` 单文件小库 default/clean top = `anilist:140407 The Greatest Estate Developer` 1.0（provider_status: anilist 1 ok / ranobedb 0 ok / openlibrary 10 ok / hardcover missing_api_key）；未全量重扫；`kind` 映射本身未改（GED 仍 kind=novel，仅回退候选） |
| **P1** | **OpenLibrary 同名异书并列（title-only 1.0）** | `Shadow Slave`（Telbat vs Guiltythree 均 1.0；clean 选错、default 修好）；`Beginning after the End`（John Henry Dam vs TurtleMe Vol.1 均 1.0；clean/default 均错）；`Overlord` default（Max Hastings 0.9367 vs AniList LN 0.9347，clean 正确） | ①OpenLibrary 结果按 `author` 与提示作者匹配度重排/降权无作者条目（同 title 时 author 权重 ≥0.15）；②作者提示做 token-set / 序无关匹配（`Maruyama Kugane` ≡ `Kugane Maruyama`）；③同 normalized title 多候选时优先“有作者匹配 + 有 year 匹配 + 卷号/书系”条目；④补用例（shadow-slave、tbate、overlord default） |
| **P1** | **AniList 续作/包含式并列（Mushoku 主 LN 排 5–6）** | 6 个 `Mushoku Tensei*` NOVEL 同分 0.8712（clean）/0.8875（default：Jobless Oblige）> 主 LN 85470 0.8691；`Re:Zero` 主 LN 85737 与 Ex/Sho 同为 0.8712（主 LN 靠 tie 序排第一，侥幸正确）；`Hell's Paradise` 主条 0.898 与 One-Shot/Side Story 0.8712 | ①包含式扩展（query 是候选前缀）时：对“主条目/最长公共标题”或 `format_hint`/作者/年份匹配给 tie-break 加分；或对标题=query+副标题 的候选按“副标题长度”降权；②series 主条目识别（AniList `format`/`relations` 无；可用 `title.romaji == query` 或候选标题最短/作者完全匹配优先）；③补用例（mushoku clean/default、re-zero clean、hells-paradise clean） |
| **P1** | **default query 规划没有回退（RE:Zero 0 候选、Hells Paradise 0.726、Overlord 0.937）** | `Re:Zero (Web Novel Edition)`→0 候选；`Hells Paradise`（缺撇号）→0.726；作者序 `Maruyama Kugane`→0.937 输给 Max Hastings；`Apotecaria` clean 0.871 误中 → default 1.0 正确 | ①default 构造：series 标题先清洗版本后缀（`(Web Novel Edition)`, `(LN)`, `(PT-BR)`, `(Official Colored)` 等）与标点/撇号变体；②若构造 query 0 候选或 top<0.78，自动回退到清洗后的 work 标题（或两者并发，取高分）；③作者 hint 序无关；④保留 `query` 回显；补用例（re-zero、hells-paradise、overlord、apotecaria） |
| **P1** | **provider 覆盖/无正解（Release That Witch、Deep Sea Embers）** | AniList 只有 manhua（被 novel kind 过滤）；OpenLibrary 无正解 → 无关书 0.83/0.87 高于 0.78；`Deep Sea` 因包含式 floor | ①对 OpenLibrary 结果加“作者/年份弱校验”：无 author 匹配且非 exact 的候选设上限（如 ≤0.75）或降权；②`Deep Sea` 这类 “query 包含候选短标题” 的包含式 floor 只在候选有 author 匹配时生效；③若目标确为 novel 且 AniList 只有 manhua：允许 manhua 条目以低分候选出现（不进入 top/auto）供人工选择；④记为 provider 覆盖限制（不一定可修到“正确”） |
| **P2** | **AniList 429（5 次）** | `centuria`、`the-boxer` clean/default/stored 的 AniList HTTP 429；`failed_providers=[anilist]`、`provider_status error=http_status_429`；候选由 MangaDex/其他补上 | 已有降级与可观测（不计 failed/不报错）；可加简单 per-provider 退避/重试（1 次、250ms）或并发限制，避免连续查询时 429；补 429 mock 单测（已有 `provider_status`） |
| **P2** | **comic kind 的 ISBN 直查 0 候选** | `isbn:…` 在 manga work → 0 候选（manga 类 provider 无 ISBN 能力）；book work → Dune 1.0 | 可接受（kind 过滤设计）；建议 API/UI 对 manga work 的 ISBN 查询给出“当前 kind 无 ISBN provider”提示，或允许 ISBN 查询越权查询 openlibrary/ranobedb/hardcover（与显式 provider 同规则）；补文档 |
| **P2** | **stored 查询仍弱** | above 3/12（全对）；`Golden Kamuy - Satoru Noda - Vol. 11` 0.631、`Vol. 01` 0.603、`Capítulo 10` 0.565、`JoJolion - Vol. 20` 0.57、`Capítulo 100` 0.491、`Blood…v01` 0.648、`Vol. 100` 0.66、`c001` 0.344 均 below；`the-boxer` 0.817、`Trigun Maximum` 0.909、`Vinland` 1.0、`Konosuba` 0.886 正确 | 产品上 UI 不应发送 stored title（留空走 default）；若必须支持：stored 查询应做与 clean 相同的“去作者/卷号/年份”提示解析并回退到清洗标题；文档写明“stored 仅适合干净标题” |
| **P2** | **作者变体未合并** | `Tappei Nagatsuki` 35 与 `NAGATSUKI Tappei` 19 等并存；`read_authors` 69（apply 后会增加）；top 列表可见同人异写 | 可选：作者归一化/别名合并（token-set 排序 + 大小写折叠）或仅展示层合并；非阻塞 |
| **P2** | **`metadata_json` 来源键细节** | GED `series_source=folder`（即使 OPF 无 series）、`sources.title=filename` for `init.html`（实际来自 HTML `<title>`）；`title_is_stem` 375 含 86 novel（声明 title 恰等于 stem）；`comicinfo_fields` 中 `AgeRating`/`Format` 不映射到顶层字段（按设计存 `metadata_json`） | 记录/文档化即可；若要让 `sources.title=html`/更精确来源，可小改；不影响当前功能 |
| **P2** | **冷扫性能** | 994.4 s（vs 628.0）；非隔离基准；GED 首图封面 + ComicInfo + 同机 IO 争用 | 在安静环境重跑一次隔离冷扫作基准；若仍需优化：GED 封面可延迟/后台提取、CBZ ComicInfo 读保持在 archive 首部（已 bounded）；热扫 4.5 s 不退化 |

**C. 非缺陷 / 已知限制（记录，不要求本轮修）**

* **外部 provider 限制**：OpenLibrary 数据质量参差（同名异书、无作者条目）；AniList 只有 manhua 的 novel 无 entry；Hardcover 需 API key（15 次 `missing_api_key`，无 key 是预期）；RanobeDB 已修好；真实网络会波动（429）。
* **`auto-match` 调度/限速**：仅手动 `POST /admin/metadata/match`（≤100/次、逐 work、无 per-provider 限速/退避、job 状态仅内存/DB 非持久队列）；未做定时/扫描后自动触发；`review queue 40–100%` 可配阈值未做（AutoAccept 固定 ≥0.90 + margin ≥0.08 + 同题共识）；`work_id` 指定单 work。这些在 `docs/metadata-review.md` 中作为范围记录。
* **`ping` 健康检查路由**：无 `/admin/metadata/providers/ping`；`provider_status` 提供了逐查询健康信号（可替代）；未实现独立 ping 属范围外。
* **`metadata_json` 锁语义**：`do_not_match=true` 阻止 auto-match 选中（409），但手动 identify/apply 仍可操作（设计）；锁不随重扫丢失（preserve-check 验证）。
* **warm rescan 的 Update 路径**：未变文件 stat-gate 跳过；真实 Update 合并由 preserve-check 的强制重提取覆盖（22:57 FINAL PASS），但**主 final 的 warm rescan 本身未触发 Update**；若未来改 stat-gate 条件，需回归 preserve-check。
* **Cover 外部抓取**：严格校验（content-type/尺寸/SSRF/重定向）；本次 AniList/OpenLibrary 封面成功（54,599 B / 23,904 B），SSRF `127.0.0.1:1` 拦截；未测试大图/慢图/超时（apply 有超时，未专门压测）。
* **`read_tags` 内容**：nhentai 成人标签进入公共 tag 空间（见 A 类）；`@Romance` 等计数含少量来自 nhentai 的标签（如 `romance` 等）；是否过滤属产品决策。
* **未验证/超范围**：浏览器端 reader 视觉/交互、EPUB HTML XSS 清理、非拉丁作者匹配（1 例韩文 author 匹配误判：`author_matches_declared 467/690`，Novels 195/196，1 例韩文归一化未匹配）、超长/Unicode tag 边界、apply 并发/多用户竞态、媒体库超过 1167 works 的规模、`init.html` 的 HTML 首图、`CBR ComicInfo`（本集合 0 个；代码支持并由单测覆盖，但真实库无 CBR ComicInfo 样本）、`CB7`（代码支持；真实库 0 个）。
* **声明的正确性不由本审计负责**：GED `language=en`、`creator=Unknown`、doujinshi `Series=original`、Tokyo Ghoul `Language=es`/无 Year、Mushoku 年份 2019 等均为容器声明值；审计只报告“声明 vs 摄取/匹配”，不判断内容真实语言/作者/年份。

### 11.2 基线 → 最终 待办映射（给 metadata / lead）

| 基线缺口（§9 行） | 最终状态 | 证据 / 备注 |
| --- | --- | --- |
| 6 家 provider 真实可用 4 家（ranobedb 404、hardcover 需 key 无配置字段） | **5/6 可用**：RanobeDB 修复（0 失败、19 候选）；Hardcover 仅缺 key（15× `missing_api_key`，不计 failed）；AniList 429 可观测（5 次） | `identify.json → providers`、`provider_status`、`failed_providers`；`docs/metadata-review.md` |
| 按 work kind 过滤 provider | ✅ 已实现（manga/novel/book/comic 四套；显式 provider 可越权）；⚠️ GED EPUB→novel 映射待修（P1） | `identify.json → provider_status` 各查询 provider 集合；GED 0 候选 |
| provider 失败可观测性（DTO 无 per-provider 状态） | ✅ `provider_status`（逐 provider candidates/ok/error）+ `failed_providers`；AniList 429→`http_status_429`；Hardcover→`missing_api_key`（不计 failed） | `identify.json`、`magic.json`；server.err 5 条 AniList 429 |
| provider ping | ❌ 未实现（范围外；`provider_status` 替代） | 无路由；docs 记录 |
| auto-match（扫描/定时触发、可配阈值） | ⚠️ 手动 `POST /admin/metadata/match` + job 轮询 + AutoAccept 规则已实现；**真实库 3/3 skipped（0 matched）**；无定时触发、无阈值配置、无 per-provider 限速；`auto_matched*` 键 0 work 写入 | `review.json`；P0/P1 建议（策略/歧义） |
| 字段锁 / 重扫保留外部元数据 | ✅ `GET/PATCH /admin/metadata/locks`、`do_not_match`、`POST match` 409；`purge_work_content_keep_cover` + 合并保留；preserve-check 22:57 PASS（外部元数据/封面/调色板/锁跨强制重提取）；warm rescan 5/5 保留 | `review.json`、`preserve-check-final/preserve-check.json`；主 final 22:39 无该修复但 warm 不触发 Update |
| 直接 URL / provider ID / ISBN 查询 | ✅ `provider:id`、URL、`openlibrary:id`、book 类 ISBN 均 1.0；manga 类 ISBN 0（kind 设计，P2 提示）；`Title - Author`/`by Author`/`(year)` 1.0；plain 仍弱（0.73–0.75） | `magic.json`（11 用例） |
| `metadata_source` / 来源可追溯 | ✅ `metadata_source`/`provider_id`/`identified_at` + 文件摄取 `source`/`sources`/`comicinfo_fields`/`series_source`/`order_source`/`cover_source` 等；apply 合并保留 | `db.json`、`apply.json` |
| 声明元数据优先级 + 标题清洗 | ✅ ComicInfo 全字段、OPF、PDF `/Info`、folder majority、filename order、fallback 清洗、`Unknown` 过滤、doujinshi `Series=original`、`LanguageISO`（postfinal）；声明 title 629/629；noisy 启发式 952 主要来自合法卷/章标题（见 §10.4） | `final/summary.json → coverage/titles`、`groundtruth.json` |
| review queue / apply / cover / SSRF | ✅ 保留并扩展：apply 带 `authors` 写入（author_changed 3/3）、外部封面 `cover_source=external`、SSRF 拦截 warning、reject 不变；`/admin/metadata/review[/{work_id}]` + dismiss；旧 `/admin/metadata/queue*` 保留 | `apply.json`、`review.json` |
| `/admin/overview` 的 git rev / 存储 | ✅ 记录 `git_rev`（d74be96）、storage/DB 大小；`read_works` 1167 | `final/cold-overview.json`、`overview.json` |
| 文档 | `docs/metadata-review.md` 已落盘（能力对照/键清单/路由/测试）；`docs/literature-metadata-report.md`（本报告）；`docs/api.md`/`docs/operator.md` 的 auto-match/locks/magic/authors 段由 lead/metadata 更新（我未改这些文件） | — |
| 本报告 §9 行（基线缺口）逐项更新 | 见上 + §10 | — |

### 11.3 建议的后续验证顺序（若时间允许）

1. 修 **P0 Bugle Call 排序** + 单测 → 重跑 `--report-only` ordering（期望 inversions 0、extras 末尾、neighbor 0/1047）；若全量重跑：只需 `Mangas` 冷扫（~13–16 min）或仅在测试库跑 `read_series` 单测 + 手工 `sort_title` 查询（可在临时 DB 用现有 88 works 复算）。
2. 修 **P0 auto-match 共识** → 用真实库 `--base-url` 重跑 `review` 段（~20 s；仅需 3 个 job，不用重扫）：期望 golden-kamuy/the-boxer matched、deep-sea skipped、`auto_matched*` 写入、重扫保留；核对 title 不改、overview/author/cover 补全、`metadata_source` 置位、`metadata_json` 保留。
3. 修 **P1 kind 映射（GED）** → 重跑 identify 的 GED clean/default/stored（~6 次查询）；期望 AniList 140407 候选/1.0 或至少 0.86+；auto-match 对 GED 的 default 仍需人工确认（当前 MangaDex/AniList 均 1.0？GED 是 manhwa → AniList 140407 + MangaDex 是否收录？修后看实际）。
4. 修 **P1 OpenLibrary 同名并列 / 作者序 / 续作 tie / default 回退** → 重跑 33 样本 identify（~2.5 min）+ 人工判定更新；期望 oracle ≥24/27、above 精确率 ≥85%、expected-no-match 仍 0 假阳性；新增真实库回归用例（shadow-slave、tbate、overlord default、mushoku、re-zero default、hells-paradise default、release-that-witch、deep-sea）。
5. 所有修复后：`nix develop -c bash scripts/check-all.sh --no-visual` + 用 final binary 复跑一次完整 `scripts/metadata-audit.mjs --base-url … --compare baseline`（或新冷扫）生成报告最终版；保留 `.nix-state/literature-audit/{baseline,final,postfinal,preserve-check*}` 产物可复核。


---

## 12. 限制与未验证项

* **真实网络与限流**：Identify/magic 走真实公网（非 mock），结果随时间变化。主 final 运行于 2026-12-24 22:59–23:03 local：**AniList 出现 5 次 HTTP 429**（centuria、the-boxer 的 clean/default/stored 查询；`failed_providers=[anilist]`、`provider_status error=http_status_429`，不计入 server error；候选由 MangaDex/MangaUpdates 补上）。基线运行未遇 429。RanobeDB 已修复（最终 0 失败），Hardcover 因无 API key 稳定 15× `missing_api_key`（不计 failed）。因此“clean/default 的 top-1 正确率”含一次瞬时 429 的影响（the-boxer 的 default 在无 AniList 候选下仍由 MangaDex 1.0 命中；若 AniList 未 429，the-boxer 的歧义判定可能不同）。
* **未做**：浏览器端 reader 的视觉/交互验证（仅 API：manifest、page/chapter/cover/resources 字节；UI 属 `scripts/visual-audit.mjs`）；EPUB 内容 HTML 的 XSS 清理审计（属安全测试）；auto-match 的定时/扫描触发、阈值配置、per-provider 限速/重试、队列持久化（实现为手动 API + job 轮询 + 内存/DB 状态；只在真实库上跑了 3 个 job）；`provider ping` 路由；非拉丁/非 ASCII 作者名归一化（1 例韩文作者未匹配；另有 `Tappei Nagatsuki`/`NAGATSUKI Tappei` 等大小写/语序变体未合并）；`read_tags` 对超长/Unicode tag 的边界；apply 并发/多用户竞态；CBR `ComicInfo` 与 `CB7` 的真实库样本（本集合 0 个；代码与单测覆盖）；`init.html` 的 HTML 首图（仅缺封面）；媒体库 >1167 works 的规模；GED 全量 identify 在 post-final 修复后的重跑（仅用单文件小库验证，见 §10.14）。
* **主 final 未重跑 post-final 修复**：主 final 的 1167 works 冷扫（17 min）+ 全量审计（3.5 min）对应 22:39 binary；`LanguageISO`（15 doujinshi）、Bugle Call 排序、GED kind 回退、外部封面 rescan 保留均以 **post-final 小库/定向复扫** 验证（§10.6、§10.11、§10.14；Bugle Call 88 works 临时库 inversions=0；GED 单文件库 default/clean top AniList 140407 1.0）。metadata 确认 `9ba71bfc…` 已含全部行为修复，`0622944b…`（23:19:19）是同一行为代码的最终 `cargo build`（其后仅 clippy/fmt/测试/文档；未单独重跑 addendum）；`515be739…` 是并发构建产物，忽略。addendum 未覆盖：GED `stored`（`Capítulo 100`）与 auto-match 对 GED 的 AutoAccept 实测（按新规则预期可 AutoAccept，但主 final 的 auto-match 3 例在 22:39 binary 上跑，未在 post-fix binary 上重跑）；88-work 临时库顺序与 945-work 真实库上下文一致性（series/order 相同，库级排序上下文不同）。主 final 的 `The Bugle Call` 253 inversions、GED identify 0 候选/OpenLibrary 0.6675、doujinshi language 0/15 如实保留在 §10 主表；未重扫全量的原因：冷扫 ~17 min，而修复仅影响 1 个系列排序（88 works）与 1 个系列（GED 222）的 identify/1 个语言字段（15 works），其余 79 系列排序、全部 1167 works 摄取、其它 31 个 identify 样本不受影响（A-类记录）。
* **声明的正确性不由本审计负责**：GED `language=en`、`creator=Unknown`、doujinshi `Series=original`、Tokyo Ghoul `Language=es`/无 Year、Mushoku 年份 2019、Overlord `Maruyama Kugane` 等均为容器声明值；审计只报告“声明 vs 摄取/匹配”，不判断内容真实语言/作者/年份。`author_matches_declared 467/690` 中 222 条未匹配是 GED `Unknown`（有意过滤）；1 条为韩文作者归一化误判。
* **ground truth 解析器限制**：ZIP 读取不支持 ZIP64（本集合无触发；0 个 CBZ/EPUB 失败）；ComicInfo 仅取简单 `<Tag>text</Tag>`（本集合无嵌套/多值触发；`Pages` 忽略）；EPUB OPF 取第一个 `dc:*` 值（本集合无多语言/多标题触发）；CBR 只列目录 + 可选 ComicInfo（本集合 0 个）；PDF 用 `mutool info`（16/46 有 `/Info`）。`declared→ingested` 匹配为启发式（title 包含、overview 去 HTML 前缀、author ASCII 归一化、tag token 精确/包含），**不是语义等价判定**；数字用于定位缺口，不应当作精确准确率。
* **noisy title 启发式**是规则集合；最终 952/1167 中 896 次命中来自合法的按卷/按章标题（见 §10.4），不能当错误率；`chapter_prefix`/`brackets`/`release_words` 等存在重叠计数。
* **排序检查口径**：`inversions` 只比较非 extras 且能解析出数值 marker 的 works（`Bugle Call` 因 `c001–c016` 无 order 而落入 `~` 尾组，被 inversion 捕获；`neighbor_mismatch=0/1047` 检查的是 `neighbors.prev/next` 与系列列表相邻关系的一致性，不替代 inversion 检查）；`order_series_lex_fail=23` 表示这 23 个系列若按字符串排序会错（与基线一致）。extras 规则（`Extras` 末尾）在基线由自然序巧合正确、最终因 `Volume N` 解析被排前，见 §10.5/§11。
* **冷扫墙钟非隔离基准**（见 §10.2）：628→994 s 的差含 GED 首图封面/ComicInfo 新提取 + 我的 smoke/postfinal 复扫并发读 + metadata 构建/测试/web 改动同机负载；样本仅一次，不足以给性能回归定论。热重扫 4.5 s 与基线 4.5/12.1 s 持平。
* **单实例串行 identify**：78 次查询 142.5 s（~1.8 s/查询；4–6 家 provider 串行 + 429/失败等待）；不评估并发/限流行为（AniList 已自然出现 429）。
* **apply 的 3 个 work 在覆盖率统计之后**：`catalog.json`/`db.json` 采集于 identify/apply 之前；apply 改动（title/overview/year/tags/authors/cover）只出现在 `apply.json` 与 §10.9 的 before/after，不影响 §10.3 覆盖率（apply 后 `read_authors`/`read_tags`/`metadata_json` 会再变，本报告已注明）。review/auto-match 同样在 apply 之后、warm rescan 前后按序执行（`review.json` 记录）。
* **`metadata_json` 来源键的边界**：`init.html` 的 `sources.title=filename` 但实际标题来自 HTML 内容/`<title>`；GED 的 `series_source=folder`（OPF 无 series 声明）；`title_is_stem=375` 含 86 个“声明 title 恰等于 stem”的 novel。均为记录粒度问题，不影响功能。
* **任务书概况与实测差异**（doujishin 15 而非 13、GED 含 222 epub + webp 目录、`init.html`、`core.*`、`Bugle Call` 5 个 loose jpg 目录等）以本报告 §2 为准（实测）。
* **时间**：基线冷扫 22:10:30–22:21:00；基线审计 22:26:43–22:29:51；主 final 冷扫 22:41:38–22:58:12；主 final attach 审计 22:59:50–23:03:20（207.6 s）；postfinal Doujinshi 复扫 22:48:47–22:49:01；preserve-check 22:53/22:57 之后；addendum 见 §10.14；报告定稿约 23:35 local。

---

## 13. 复现与产物

**产物清单**（基线 `baseline/`、主 final `final/` 同构；另有 postfinal / preserve-check / addendum 目录，完整列表见附录 B）：

| 文件 | 内容 |
| --- | --- |
| `environment.json` | 采样时间、Node/Python/unrar/mutool/nix、nixpkgs rev、挂载信息、uname |
| `inventory.json` | 6060 文件盘点：top-level、扩展名、非媒体分类、root 外文件、每库 files/media/by_ext/non_media |
| `groundtruth.json` | 1167 media 的独立容器解析（ComicInfo 字段、OPF、PDF Info/pages、CBR 列表、页图数）；`containers`/`declared_by_library`/`series` 聚合 |
| `cold-scan.json` + `cold-overview.json` + `cold-scan-raw.json` | 冷扫（`/admin/scans` 原始 + 归并后的 5 库墙钟/created/errors + `/admin/overview` 存储/DB 大小）与说明；`guard-marker-before-scan` 为冷扫前 marker |
| `scan.json` | 脚本 attach 触发的热重扫：triggered、timeline、final ScanProgressDto、wall_ms、timed_out |
| `server.err` / `server-log-summary.json` | server stderr 原文与解析（WARN/ERROR/慢查询/provider 失败计数；identify 的 429 在 `server.err` 末尾，scan 时的 `server-log-summary` 只覆盖扫描时段） |
| `overview.json` | 审计后 `/admin/overview`（存储/DB 大小、计数） |
| `catalog.json` | 全部 works card + detail 附加（language/source_path/metadata_source/neighbors/chapters）、series 顺序、facets、search 探针（@tag、文本） |
| `db.json` | 只读 `library.db` 快照（1167 works 原始列/`metadata_json`/authors/tags/series/queue/counts/DB 大小） |
| `reader.json` | 13 个 reader 探针：manifest、首内容（page0/chapter）、封面、neighbors、耗时 |
| `identify.json` | 33 样本 × (clean + default + 12 stored) 查询：candidates（含 authors/format_hint）、score、per_provider、provider_status、failed/log_failures、耗时、响应键、default query 回显 |
| `magic.json` | 11 个特殊查询（provider:id / URL / openlibrary:id / book-ISBN / manga-ISBN / title+author 提示式与 plain / year / pt-BR 书名） |
| `apply.json` | 4 步 apply/queue/approve/reject：payload（含 authors）、queue item、before/after、cover、activity、DB 行/作者行、metadata_json 键 |
| `review.json` | locks（PATCH/GET/409/unlock）、auto-match（3 job：start/轮询/终态/diff/auto_matched 键）、review alias（apply→pending→dismiss→0）、warm rescan 保留（5/5）、activity 请求日志、availability |
| `guards.json` + marker | 只读 guard（marker 信息 + 各阶段 `find -newer` 结果） |
| `manual-judgments.json` | 人工判定（33 clean + 33 default + 12 stored；verdict/provider/reviewed_title/score/notes） |
| `run.json` | 运行元数据（命令、label、binary sha/rev、开始/结束、artifacts 列表） |
| `summary.json` / `summary.md` | 全部聚合 + 指标 + 基线对比（`--compare`）+ 自动渲染的 Markdown 摘要 |

**复现**：命令见附录 C 与 §3.3；另见 `tests/literature/README.md`（指向本审计 harness、报告与产物，非 cargo 测试目标）。要点：
* 主 final 为 `--base-url` attach 模式（冷扫先于脚本手工触发并保存 `cold-scan.json`，脚本 `scan.json` 是热重扫；两者都保留；冷扫数据不参与 `summary` 的 `scan_wall_s` 口径——**`summary.metrics.scan_wall_s` 在 final 为 994.4，来自 `cold-scan.json`**）。
* `--report-only` 离线重建 `summary.*`（合并 `manual-judgments.json` 与 `--compare` 目录的 `summary.json`）；`--preserve-check`、`--addendum-check` 为独立小检查（§10.11/§10.14）。
* 二进制以 `bin/` 快照 sha 为准（`server/target/debug/vundabar-server` 路径可能被并发 cargo test 瞬时覆盖）；`final/run.json → binary`、`preserve-check*/preserve-check.json → binary`、`addendum.json → binary` 均记录实际 sha/mtime/rev。

**运行时间线（local，2026-12-24）**：22:05 任务/环境勘查 → 22:10:25 marker；22:10:30 基线冷扫启动 → 22:21 完成（628 s）→ 22:26:43–22:29:51 基线审计（热扫 4.5 s → catalog 19.5 s → groundtruth 10 s → reader → identify 148 s → apply 3.5 s → guard 0 写入）→ 22:30–22:36 修脚本（ComicInfo 解析、DB cast、样本、magic、reader、manual、default 判定、preserve/addendum）→ 22:39:15 主 final binary（`1b54c81f…`/`d74be96`）冻结 → 22:41:37 marker → 22:41:38 final 冷扫启动 → 22:48:47–22:49:01 Doujinshi postfinal 复扫（22:47:22 binary `4bebe986…`）→ 22:53:16 / 22:57:25 binary（`10f22847…`/`c84dd00a…`）→ preserve-check（22:53 与 22:57 两次，均 PASS）→ 22:58:12 final 冷扫完成（Mangas 994.4 s）→ 22:59:50–23:03:20 final attach 审计（207.6 s）→ 23:04–23:10 写 manual（78 条）+ `--report-only` 重建 summary → 23:06–23:11 补 magic 11 用例（重跑）→ 23:12–23:18 报告 §0/§10/§11/§12/§13 主体 → 23:16:14 post-fix binary（`9ba71bfc…`/HEAD `2d00d417`）→ 23:19–23:22 addendum（Bugle Call + GED）→ 23:23–23:30 报告定稿与消息 lead。**（§10.14 记录 addendum 的确切结果与 binary；若 post-fix binary 在定稿前又被 metadata 重建，以 `addendum.json → binary` 为准。）**

---

### 附录 A. 33 个 Identify 样本逐条判定（final；人工判定 + 自动 top）

判定符号：✅ correct（top 为正确作品/系列，允许版本/卷册差异并在 `manual-judgments.json` 注释）；❌ wrong（top 为错误作品；若 top 分数低于 0.78 则同时是无害假阳性）；↓ below（top 是正确条目但分数 < 0.78，不会被自动采用）；∅ none（0 候选）；⚠️ ambiguous（本次无）。括号内为 `top_score`。

| 样本 | 库/格式 | clean | default（无 q） | stored（传清洗后存储标题） |
| --- | --- | --- | --- | --- |
| `vinland-saga` | Mangas/pdf | ✅ correct · anilist:Vinland Saga (1) | ✅ correct · anilist:Vinland Saga (1) | ✅ correct · mangaupdates:VINLAND SAGA (1) |
| `vagabond` | Mangas/cbz | ✅ correct · anilist:Vagabond (1) | ✅ correct · anilist:Vagabond (1) | ❌ wrong · mangaupdates:Riria 01 (0.6032) |
| `golden-kamuy` | Mangas/cbz | ✅ correct · anilist:Golden Kamuy (1) | ✅ correct · anilist:Golden Kamuy (1) | ❌ wrong · mangaupdates:Golden Kamuy dj - Datura (0.6308) |
| `tokyo-ghoul` | Mangas/cbz | ✅ correct · anilist:Tokyo Ghoul (1) | ✅ correct · anilist:Tokyo Ghoul (1) | ❌ wrong · mangaupdates:10 Carat (0.5649) |
| `trigun` | Mangas/cbz | ✅ correct · anilist:TRIGUN (1) | ✅ correct · anilist:TRIGUN (0.9737) | — |
| `trigun-maximum` | Mangas/cbr | ✅ correct · anilist:Trigun Maximum (1) | ✅ correct · anilist:Trigun Maximum (1) | ✅ correct · mangadex:Trigun Maximum (0.9088) |
| `jojo-part-7` | Mangas/cbr | ✅ correct · mangadex:JoJo no Kimyou na Bouken: Part 7 - Ste (1) | ✅ correct · mangadex:JoJo no Kimyou na Bouken: Part 7 - Ste (1) | ❌ wrong · mangaupdates:Signal 100 (0.6605) |
| `jojolion` | Mangas/cbr | ↓ below · anilist:JoJo’s Bizarre Adventure: Part 8—JoJol (0.5782) | ✅ correct · mangadex:JoJo no Kimyou na Bouken: Part 8 - JoJ (1) | ↓ below · anilist:JoJo’s Bizarre Adventure: Part 8—JoJol (0.57) |
| `mob-psycho` | Mangas/pdf | ✅ correct · anilist:Mob Psycho 100 (1) | ✅ correct · anilist:Mob Psycho 100 (1) | — |
| `blood-on-the-tracks` | Mangas/cbz | ✅ correct · anilist:Blood on the Tracks (1) | ✅ correct · anilist:Blood on the Tracks (1) | ❌ wrong · mangaupdates:Bless the Blood (0.6477) |
| `hells-paradise` | Mangas/cbz | ✅ correct · anilist:Hell’s Paradise: Jigokuraku (0.898) | ❌ wrong · mangaupdates:Paradise (0.7265) | — |
| `centuria` | Mangas/cbz | ✅ correct · mangadex:Centuria (1) | ✅ correct · mangadex:Centuria (1) | — |
| `the-boxer` | Mangas/cbz | ✅ correct · mangadex:The Boxer (1) | ✅ correct · mangadex:The Boxer (1) | ✅ correct · mangaupdates:The Boxer (0.817) |
| `bugle-call` | Mangas/cbz | ✅ correct · anilist:The Bugle Call: Song of War (1) | ✅ correct · anilist:The Bugle Call: Song of War (1) | ❌ wrong · mangaupdates:Ice no Oto (0.3442) |
| `greatest-estate-developer` | Mangas/epub | ❌ wrong · openlibrary:The greatest grid (0.6675) | ❌ wrong · openlibrary:The greatest grid (0.6675) | ❌ wrong · openlibrary:Capítulos de historia luqueña (0.4909) |
| `kenki-renka` | Mangas/cbz | ✅ correct · anilist:Kenki Renka: Re:Zero kara Hajimeru Ise (1) | ✅ correct · mangadex:Kenki Renka: Re:Zero kara Hajimeru Ise (0.9737) | — |
| `konosuba` | Novels/epub | ✅ correct · openlibrary:Konosuba (1) | ✅ correct · anilist:Konosuba: God's Blessing on This Wonde (0.9617) | ✅ correct · ranobedb:Konosuba: God's Blessing on This Wonde (0.8859) |
| `overlord` | Novels/epub | ✅ correct · anilist:Overlord (1) | ❌ wrong · openlibrary:Overlord (0.9367) | — |
| `mushoku-tensei` | Novels/epub | ❌ wrong · anilist:Mushoku Tensei: Redundant Reincarnatio (0.8712) | ❌ wrong · anilist:Mushoku Tensei: Jobless Oblige (0.8875) | — |
| `lord-of-mysteries` | Novels/epub | ✅ correct · openlibrary:Lord of Mysteries, Vol. 1 (1) | ✅ correct · openlibrary:Lord of Mysteries, Vol. 1 (1) | — |
| `shadow-slave` | Novels/epub | ❌ wrong · openlibrary:Shadow Slave (1) | ✅ correct · openlibrary:Shadow Slave, Book 1 (0.8239) | — |
| `omniscient-reader` | Novels/epub | ✅ correct · openlibrary:OMNISCIENT READER's VIEWPOINT (light N (1) | ✅ correct · openlibrary:OMNISCIENT READER's VIEWPOINT (light N (1) | — |
| `coiling-dragon` | Novels/epub | ✅ correct · openlibrary:Coiling Dragon (1) | ✅ correct · openlibrary:Coiling Dragon (0.8981) | — |
| `release-that-witch` | Novels/epub | ❌ wrong · openlibrary:Monique Release That Witch (0.8327) | ❌ wrong · openlibrary:Monique Release That Witch (0.7848) | — |
| `deep-sea-embers` | Novels/epub | ❌ wrong · openlibrary:Deep Sea (0.87) | ❌ wrong · openlibrary:Deep Sea (0.8387) | — |
| `tbate` | Novels/epub | ❌ wrong · openlibrary:Beginning after the End (1) | ❌ wrong · openlibrary:Beginning after the End (0.9315) | — |
| `re-zero` | Novels/epub | ✅ correct · anilist:Re:ZERO -Starting Life in Another Worl (0.8712) | ∅ none · 0 cand | — |
| `apotecaria` | Novels/epub | ❌ wrong · openlibrary:Apotecaria de Santa Maria de Vallbona (0.8712) | ✅ correct · anilist:The Apothecary Diaries (1) | — |
| `guerra-dos-chips` | Books/epub | ∅ none · 0 cand | ∅ none · 0 cand | — |
| `capella-fanfic` | Books/epub | ∅ none · 0 cand | ∅ none · 0 cand | — |
| `article-hqse` | Articles/pdf | ∅ none · 0 cand | ∅ none · 0 cand | — |
| `doujin-nhentai-234744` | Doujinshi/cbz | ❌ wrong · mangaupdates:NieR: Automata dj - ReplicA (0.6497) | ❌ wrong · mangaupdates:Astriber (0.323) | — |
| `doujin-nhentai-448244` | Doujinshi/cbz | ❌ wrong · mangaupdates:The Unattainable Flower and the Normal (0.6731) | ❌ wrong · mangaupdates:The Unattainable Flower and the Normal (0.5962) | — |

* 判定完整理由/正确条目 id 见 `final/manual-judgments.json`（`<key>#clean|default|stored`，`verdict/provider/reviewed_title/score/notes`；共 78 条 = 33 clean + 33 default + 12 stored）。
* 汇总：clean ✅20 / ❌9 / ↓1 / ∅3；default ✅20 / ❌9 / ∅4；stored ✅4 / ❌7 / ↓1。expected-match 27 个：clean 19✅/7❌/1↓；default 19✅/7❌/1∅；oracle 22✅/5❌（mushoku、tbate、release-that-witch、deep-sea-embers、greatest-estate-developer）。

### 附录 B. 最终产物清单（`.nix-state/literature-audit/`）

| 路径 | 内容 |
| --- | --- |
| `bin/vundabar-server-final` | 主 final binary 快照（22:39:15，sha `1b54c81f…`，rev `d74be96`） |
| `bin/vundabar-server-postfinal` | postfinal LanguageISO binary（22:47:22，sha `4bebe986…`） |
| `bin/vundabar-server-final2` / `-final3` | 22:53:16（`10f22847…`）/ 22:57:25（`c84dd00a…`）；preserve-check 用 |
| `bin/vundabar-server-postfix-*` | Bugle Call/GED addendum 用 post-final binary（见 §10.14） |
| `baseline/` | 基线 24 个产物（见 §13 表）；`cold-scan.json`、`manual-judgments.json` 等 |
| `final/` | 主 final 全部产物：`cold-scan.json`/`cold-overview.json`/`scan.json`/`catalog.json`/`db.json`/`groundtruth.json`/`reader.json`/`identify.json`/`magic.json`/`apply.json`/`review.json`/`guards.json`/`server.err`/`server-log-summary.json`/`overview.json`/`manual-judgments.json`/`run.json`/`summary.json`/`summary.md`；`cold-scan-raw.json`、`guard-marker-before-scan`、`cold-overview.json` |
| `doujinshi-postfinal/` | Doujinshi-only LanguageISO 复扫（15 works；`summary.*`、`identify.json=null`、`reader.json`、`run.json` 等） |
| `preserve-check/`、`preserve-check-final/` | 强制重提取保留检查（`preserve-check.json`、`server.err`；22:53 / 22:57 binary） |
| `bugle-postfix/`、`ged-postfix/` | §10.14 addendum 产物（`order.json`/`report.json`/`server.err`；GED `work.json`/`identify-*.json`/`report.json`） |
| `smoke/` | 开发期小库 smoke（Books+Articles+Doujinshi，spawn 模式；验证 ComicInfo/doujinshi/apply/review 路由；EXIT=0；不用于报告数字） |
| `addendum.json`、`addendum.log` | §10.14 汇总与运行日志 |
| `baseline-audit.log`、`final-audit.log`、`smoke.log`、`doujinshi-postfinal.log`、`preserve-check*.log` | 运行日志（可复核步骤/耗时） |

### 附录 C. 复现命令（最终）

```bash
# 0) 构建/冻结主 final binary 后，启动独立 data dir 的 server（见 §3.3 的 env.yaml 模板）：
#    冷扫：POST /api/v1/admin/scan {}  →  结束后抓 /admin/scans + /admin/overview 存 final/cold-scan*.json
#    （本次：22:41:38 触发，22:58:12 完成；5 库 1167 works / 0 errors）
# 1) 主 final attach 审计（服务器保持运行；脚本自动热扫 + 采集 + identify + magic + apply + review + guard）：
XDG_CACHE_HOME="$PWD/.nix-cache" XDG_STATE_HOME="$PWD/.nix-state" NIX_CONFIG='eval-cache = false' \
nix develop .# --command bash -c 'node scripts/metadata-audit.mjs \
  --base-url http://127.0.0.1:48641 \
  --server-log /tmp/vundabar-lit-final/logs/server.err \
  --guard-marker /tmp/vundabar-lit-final/guard-marker \
  --output-dir .nix-state/literature-audit/final \
  --compare .nix-state/literature-audit/baseline \
  --run-label final' > .nix-state/literature-audit/final-audit.log 2>&1
# 2) 人工判定（编辑 final/manual-judgments.json）后离线重建 summary：
node scripts/metadata-audit.mjs --report-only --output-dir .nix-state/literature-audit/final \
  --compare .nix-state/literature-audit/baseline --run-label final
# 3) postfinal 小库复扫（LanguageISO）：spawn 模式、全新 DB、仅 Doujinshi：
node scripts/metadata-audit.mjs --server-bin .nix-state/literature-audit/bin/vundabar-server-postfinal \
  --only-libraries Doujinshi --skip-identify --output-dir .nix-state/literature-audit/doujinshi-postfinal \
  --run-label doujinshi-postfinal
# 4) 强制重提取保留（preserve-check；用 22:57 FINAL binary）：
node scripts/metadata-audit.mjs --preserve-check --server-bin .nix-state/literature-audit/bin/vundabar-server-final3 \
  --only-libraries Doujinshi --output-dir .nix-state/literature-audit/preserve-check-final
# 5) post-final addendum（Bugle Call 顺序 + GED AniList 回退；用 post-fix binary）：
node scripts/metadata-audit.mjs --addendum-check --server-bin .nix-state/literature-audit/bin/vundabar-server-postfix-<sha> \
  --output-dir .nix-state/literature-audit
```

* 所有运行都需 `mutool`/`unrar` 在 PATH（`nix develop` 或把 devshell 的 `mupdf-1.27.2-bin`、`unrar-7.3.1` 放入 PATH）；`--base-url` 模式需服务器已 `POST /api/v1/admin/setup` 并启用 provider（脚本会幂等处理）。
* 服务器启动/停止：本次由我手工启动并保留 `/tmp/vundabar-lit-final`（日志/env/jar 可抽查）；脚本 `--server-bin` 模式自建 DB 并在结束时停止。

