# Profiling, Benchmarking & Memory Verification Playbook

严禁凭直觉优化。每次 Perfomatics / Memorymaxxing 改动前先采集基线，改动后在同等条件复测。

## 1. OS 级 RSS 与硬内存上限压测（Linux）
- **实时观测进程 RSS / HWM / 匿名页**：
  ```sh
  grep -E 'VmRSS|VmHWM|RssAnon|RssFile' /proc/$PID/status
  cat /proc/$PID/smaps_rollup
  ```
- **cgroup v2 硬限额复现与峰值验证**（无需 root）：
  ```sh
  systemd-run --user --scope -p MemoryHigh=256M -p MemoryMax=512M \
    ./target/release/vundabar-server
  ```
  读取 cgroup 的 `memory.peak` 与 `memory.events`（确认 `oom_kill 0`、`high` 触发次数）。

## 2. 堆分配点与生命周期剖析
- **`dhat-rs`（精确统计总分配次数、峰值 `max_bytes` 与滞留字节）**：
  在测试/临时 feature 下挂 `#[global_allocator] static ALLOC: dhat::Alloc = dhat::Alloc;`，运行后用 `dh_view.html` 查看 `At t-gmax`（峰值时刻谁占着堆）与 `At t-end`（退出前谁未释放）。
- **`heaptrack`（零改代码，追踪真实 release 二进制）**：
  ```sh
  heaptrack ./target/release/vundabar-server
  heaptrack_print heaptrack.vundabar-server.*.zst | head -n 80
  ```
- **`valgrind --tool=massif`**（适合单测/短任务详细时间线堆快照）：
  ```sh
  valgrind --tool=massif --pages-as-heap=yes ./target/release/my_bench
  ms_print massif.out.*
  ```

## 3. 类型体积与二进制体积检查
- **结构体与枚举大小审计**：
  ```sh
  RUSTFLAGS="-Z print-type-sizes" cargo +nightly check --release
  ```
- **按 Crate / 函数查二进制膨胀**：
  ```sh
  cargo bloat --release --crates
  cargo bloat --release -n 30
  ```

## 4. CPU 剖析、基准测试与汇编验证
- **CPU 火焰图**：`samply record ./target/release/...` 或 `perf record -g --call-graph dwarf ...`。
- **微基准**：`criterion` / `divan` 务必 `--release`、`incremental = false`，输入输出全包 `std::hint::black_box`。
- **CLI / 端到端对比**：`hyperfine --warmup 3 'old_cmd' 'new_cmd'`。
- **查汇编（确认消越界、内联与 SIMD）**：`cargo asm --release my_crate::hot_module::hot_fn`。

## 5. Web / WASM 内存验证
- Chromium DevTools → **Memory**（Heap Snapshot 对比切换 Tab / 滚动 Webtoon 前后 `Detached HTMLImageElement` 与 `ArrayBuffer` 数量）与 **Performance Monitor**（`JS heap size`、`DOM Nodes`）。
- 验证 WASM 线性内存稳定：在控制台检查 `wasmMemory.buffer.byteLength` 经过多次取色/滚动后不持续增长。
