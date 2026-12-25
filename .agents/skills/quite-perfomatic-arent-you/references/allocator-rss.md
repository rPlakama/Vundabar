# Allocator Tuning, Linux RSS Anatomy & HWM Reclamation

在长生命周期 Rust 服务端（扫描、搜索索引、图片/媒体处理）中，“对象已 drop 但 RSS 降不下去” 90% 源自 **glibc arena 碎片** 或 **容器高水位容量滞留**。

## 1. 读懂 Linux 内存指标
```sh
# 查看单个进程的真实匿名内存、私有脏页与峰值水位
cat /proc/$PID/smaps_rollup
grep -E 'VmRSS|VmHWM|RssAnon|RssFile|RssShmem' /proc/$PID/status
```
- **`VmHWM`**：进程启动以来的峰值 RSS（排查瞬时 OOM 的金标准）。
- **`RssAnon` + `Private_Dirty`**：真正属于进程堆/栈/匿名映射且不可被 OS 直接丢弃的内存。
- **`RssFile`**：文件页缓存与二进制映射（受内存压力时内核可回收，但不应被全盘顺序扫描污染）。

## 2. 分配器选型与调优
- **glibc `malloc`（默认）**：
  - 多线程下默认创建最多 `8 × CPU核数` 个 arena，极易导致跨线程 free 后空洞无法合并、RSS 虚高。
  - 若留用 glibc：部署环境设 `MALLOC_ARENA_MAX=2`（或 `4`），并在大批量任务（如全库扫描/索引重建）结束后可评估调用 `malloc_trim(0)` 归还空闲页。
- **`mimalloc`**（推荐多线程高吞吐 + 低延迟归还）：
  - 线程本地小页分段、极低碎片；可通过 `MIMALLOC_PURGE_DELAY=10`（ms）控制将空闲页通过 `MADV_DONTNEED` 归还 OS 的速度。
- **`tikv-jemallocator`**（推荐可控衰减 + 内置堆剖析）：
  - 配合 `_RJEM_MALLOC_CONF="dirty_decay_ms:5000,muzzy_decay_ms:5000,narenas:4"` 快速将脏页退还 OS；生产排查可开 `prof:true` + `jeprof`。
- **原则**：更换 `#[global_allocator]` 必须用真实负载实测 **峰值 `VmHWM`**、**扫描后稳态 `RssAnon`** 与 **吞吐**，禁止盲换。

## 3. 消除高水位容量滞留（HWM Leaks）
- `Vec::clear()`、`String::clear()`、`HashMap::clear()` **不会释放底层堆内存**！若某次批处理把缓冲撑到 32 MiB，之后即使只存 1 KiB 也会永久占 32 MiB。
- **修复模式**：
  ```rust
  buf.clear();
  if buf.capacity() > BASELINE_CAP {
      buf.shrink_to(BASELINE_CAP);
  }
  ```
- 临时工作缓冲尽量限定在任务/请求局部作用域，任务结束自动 `Drop`，不要放进长生命周期 `Arc<Mutex<Vec<u8>>>` 或 `thread_local!` 永久持有峰值。

## 4. 审查长生命周期静态集合与 `Arc` 环
- 全局/单例 `OnceLock<DashMap<K, V>>`、`Mutex<HashMap<K, V>>`（如按 `item_id` 建的锁表、取消标志集合、状态表）必须具备 **淘汰/清理路径**：
  - 按 ID 的锁表：释放锁后检查 `Arc::strong_count(&lock) == 2`（仅 map + 当前持有者）即 `remove_if` 回收；
  - 取消/完成状态集合：在对应的 `prune_*()` 周期中同步清理。
- 避免 `Arc` 相互引用成环；缓存或反向引用改用 `Weak<T>`，并定期清理失效 `Weak`。
