# Streaming I/O, Byte-Budgeted Caches & SQLite Memorymaxxing

最立竿见影的 Memorymaxxing 往往不是微调 8 字节，而是砍掉一次 64 MiB 整文件读入或 200 MiB 解码峰值。

## 1. 零整读（Zero-Slurp）HTTP 与文件 I/O
- **HTTP 静态/媒体/艺术品响应**：
  - 绝不用 `tokio::fs::read(&path)` + `Body::from(bytes)` 发送大文件；改用 `tokio::fs::File::open` + `tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024)` + `Body::from_stream`。
  - **先校验 `If-None-Match` 再碰磁盘**：若 DB（如 `artwork_cache.content_hash`）已有内容哈希，直接构造 `ETag` 命中 `304 Not Modified`，零磁盘读、零 SHA-256 重算、零堆分配。
- **存在性检查与原子落盘**：
  - 检查缓存是否存在用 `Path::is_file()` / `tokio::fs::try_exists()`，绝不把文件读进 `Vec<u8>` 再 `.is_some()` 丢弃。
  - 子进程已写出临时文件时，同文件系统直接 `std::fs::rename` 原子替换，禁止读回内存再重写一遍。
- **顺序扫描防 Page Cache 膨胀**：大文件顺序扫描/校验后，Linux 下可用 `posix_fadvise(fd, 0, 0, POSIX_FADV_DONTNEED)` 提示内核及时回收文件页缓存。

## 2. 有界解析与防解压炸弹
- **图片解码必须设 `image::Limits`**（防止 100 KiB 恶意/畸形 PNG 解压出 1 GiB RGBA 缓冲）：
  ```rust
  let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
      .with_guessed_format()?;
  let mut limits = image::Limits::default();
  limits.max_image_width = Some(16_384);
  limits.max_image_height = Some(16_384);
  limits.max_alloc = Some(128 * 1024 * 1024); // 128 MiB hard cap
  reader.limits(limits);
  ```
- **仅取色/缩略图时**：解码后立刻 `thumbnail()` 降采样再转 RGBA8，不要保留全分辨率 `DynamicImage` 与 `RgbaImage` 两份大缓冲同时存活。
- **子进程 / 归档读取**：绝不对 `unrar`/`mutool`/`ffmpeg` 输出调用无上限 `Command::output()` 再事后检查大小；改用 `Stdio::piped()` + `Read::take(MAX_BYTES + 1)` 流式截断并立刻 `kill()` 超限进程。
- **文本 / EPUB / JSON 解析**：先检查 `metadata().len() <= MAX_BYTES`，或用流式读取（`BufReader` / `serde_json::from_reader`），避免同时把整本 EPUB 所有章节和资源全驻留内存。

## 3. 字节预算缓存（Byte-Budgeted LRU）
- 缓存必须跟踪 `current_bytes` 与 `max_bytes`，每次插入按实际 `bytes.len()`（或解码像素 `w * h * 4`）计费并淘汰最旧项直到满足预算。
- **重建双峰（2× Peak）治理**：
  - 索引/快照重建时，若旧快照在 `slot.replace(new)` 前一直存活，峰值内存是稳态的 2 倍；预算检查必须把进入构建前的 `.fetch_all()` / 临时 `HashMap` 也计入或改用流式分批加载。
  - 若多空间共享内存预算，总预算应按整体分配而非每空间各自叠满。

## 4. SQLite 内存调优
- **连接池成本公式**：总 SQLite 内存 ≈ `active_connections × (|cache_size| + sqlx statement_cache)`。
  - 16 条空闲连接 × 默认 2 MiB cache = 32 MiB 长期占用。
  - 设合理 `max_connections` 与 `idle_timeout(Duration::from_secs(60))`，让空闲连接释放各自 page cache 与 statement cache。
- **必备内存 PRAGMA**：
  - `PRAGMA cache_size = -4000;`（每连接 4 MiB，按 DB 读写热度差异化配置，如 `media.db` 可更小 `-2000`）。
  - `PRAGMA temp_store = FILE;`（大 `ORDER BY` / `GROUP BY` 临时表不撑爆匿名内存，或可控 `MEMORY`）。
  - `PRAGMA journal_size_limit = 67108864;`（64 MiB，防止大扫描事务后 WAL 文件长期驻留高水位）。
  - 大批量扫描/迁移结束后可执行 `PRAGMA shrink_memory;` 归还 SQLite 空闲页缓存。
- **大结果集流式消费**：扫描剪枝或全库索引构建避免连续多次 `.fetch_all()` 装入几十万 `SqliteRow`，优先用 `sqlx::query(...).fetch(pool)`（`TryStreamExt`）流式处理或分页 keyset 扫描。
