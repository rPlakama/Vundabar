---
name: rust-perfomatics
description: 极致优化 Rust 速度、吞吐、内存占用与峰值 RSS（Memorymaxxing + Perfomatics）。适用于性能优化、内存压缩、RSS 回收、OOM/泄漏排查、结构体打包、分配器调优、流式 I/O、字节预算缓存、SQLite/Tokio/WASM/Web 内存边界、基准测试、查汇编及 Cargo 发布配置调优。
---

# Rust Perfomatics & Memorymaxxing

剖析驱动的速度、吞吐与内存极致工程：低峰值 RSS（`VmHWM`）、低堆抖动、严格字节预算、零无界泄漏、紧凑 LLVM 代码生成。**每次改动前后必测，无实测收益即回滚。**

## 内存优先铁律（Memory-First Invariants）

1. **区分四层内存指标**：Live Heap（`dhat`）≠ 峰值水位（`VmHWM`）≠ OS 匿名常驻集（`RssAnon` / `Private_Dirty`）≠ 文件页缓存（`RssFile`）。只看 Live Heap 会漏掉 glibc arena 碎片与容量滞留。
2. **`.clear()` 永不释放堆容量**：长生命周期守护进程/工作线程中，`Vec::clear()` / `HashMap::clear()` / `String::clear()` 会永久保留峰值容量；突发任务后必须 `shrink_to(baseline)` 或 `drop` 替换。
3. **字节预算优于条数上限**：所有缓存、队列、Ring Buffer、DOM Keep-Alive 都必须按**估算字节上限**（或字节+条数双上限）淘汰，严禁只按条数或完全无界。
4. **流式优先，严禁无界整读**：绝不把几十 MiB 媒体/图片/归档/全表 SQL 结果一次性读进 `Vec<u8>` 或 `Vec<Row>`；先查 DB `ETag`/元信息，再流式传输（`ReaderStream` / `BufReader` / `sqlx::fetch` / `Read::take`）。
5. **有界并发防内存放大**：CPU/内存密集型任务（解码、转码、解压、渲染、全库扫描）必须经全局 `Semaphore` 限流；Tokio `spawn_blocking` 默认 512 线程无界放大峰值 RSS。
6. **WASM 线性内存只增不减**：`wasm32` 一旦 `memory.grow` 永不归还浏览器；绝不向 WASM 传全分辨率像素或无界数组，先在 JS 缩放到最小尺寸。

## 流程

1. **先测基线**：`--release` + `incremental = false`，同时记录吞吐/延迟与 `/proc/$PID/smaps_rollup`（`Rss`、`Pss`、`Private_Dirty`）+ `VmHWM`。
2. **定性瓶颈**：按需查阅下方参考手册，优先消除无界泄漏与多倍缓冲峰值，再收紧数据布局、分配器、I/O 与并发。
3. **单改复测**：隔离单次改动对比基线；无实测收益（或以不可接受复杂度换微弱收益）立即回滚。

## 参考手册路由（按需加载）

| 场景 / 维度 | 必读手册 |
| :--- | :--- |
| 结构体字段重排、对齐填充、Niche 优化、SoA、枚举装箱、驻留字符串 | [memory-layout.md](references/memory-layout.md) |
| 分配器（`mimalloc`/`jemalloc`/glibc arena）、RSS 归还、`malloc_trim`、HWM 容量滞留、静态 Map 泄漏 | [allocator-rss.md](references/allocator-rss.md) |
| 流式 HTTP/文件 I/O、解压炸弹 `image::Limits`、字节预算缓存、SQLite PRAGMA 与连接池内存 | [streaming-and-budgets.md](references/streaming-and-budgets.md) |
| Tokio 大 `Future` 装箱、全局 `Semaphore`、WASM 线性内存上限、Web `ImageBitmap`/Blob/DOM 回收 | [async-wasm-web.md](references/async-wasm-web.md) |
| 剖析与验证命令清单（`dhat`、`heaptrack`、`smaps_rollup`、cgroup v2 `memory.peak`、`samply`、`cargo asm`） | [profiling-verification.md](references/profiling-verification.md) |

## 高频避坑

- **盲目 `#[inline(always)]`**：撑爆 I-cache 反降速，须用 `cargo asm` 与基准验证。
- **过早 `unsafe`**：迭代器、`chunks_exact` 与前置切片 `&s[..n]` 常追平 `get_unchecked`；仅汇编证实残留越界检查后才考虑。
- **索引重建 2× 峰值**：构建新索引期间旧索引仍存活，须为重建预留预算或先释放旧槽位。
- **只看 `free` 不看 `Private_Dirty`**：Linux 页面缓存随时可回收，真正触发 OOM Killer 的是 `RssAnon` + `Private_Dirty` + `Shmem`。
- **条件反射换锁**：Linux 下 `std::sync::Mutex` 基于 futex，先剖析锁竞争再考虑换 `parking_lot`。
