---
name: rust-perfomatics
description: 极致优化Rust速度、吞吐与内存。适用于性能优化、perfomancemaxxing、性能剖析、基准测试、降堆分配、缓存局部性、查汇编及Cargo发布配置调优。
---

# Rust Perfomatics

剖析驱动的Rust极致优化：高吞吐、低堆抖动、紧凑LLVM代码生成。每次改动前后必测。

## 适用场景

- 审计或重构热路径代码。
- 削减堆分配、内存占用或缓存未命中。
- 消除越界检查、动态分发或锁竞争。
- 调优 `Cargo.toml`、分配器、SIMD 或 PGO。

## 流程

1. **先测基线。** 务必 `--release` 且 `incremental = false`。

   - CPU：`samply`、`perf`、`cargo flamegraph`。
   - 基准：`criterion`/`divan` 配 `std::hint::black_box`；CLI 用 `hyperfine`。
   - 堆：`dhat-rs`、`heaptrack` 定位分配点与峰值 RSS。
   - 汇编：`cargo asm`（`cargo-show-asm`）查越界、内联与 SIMD。

2. **重构数据布局。** 缓存未命中是首要瓶颈。

   - 优先连续存储（`Vec`、Arena、索引句柄），避免指针追踪（`Box`、`Rc`/`Arc`、`LinkedList`）。
   - 热循环仅访部分字段时改用 SoA。
   - 缩减热类型：用 `u32`/`u16` 索引、Box 罕见大 `enum` 变体、查 `size_of`，静态数据用 `into_boxed_slice()`/`into_boxed_str()` 冻结。

3. **砍热路径分配。**

   - `with_capacity` 预分配，`.clear()` 复用缓冲。
   - 小数据内联（`SmallVec`、`ArrayVec`、`CompactString`），借用优先 `Cow<str>`。
   - 传 `&[T]`/`&str`，去冗余 `.clone()`，链式迭代器替代中间 `.collect()`。

4. **释放 LLVM 优化。**

   - 迭代器与 `chunks_exact` 优于裸索引（消越界+自动向量化）；必须索引时先前置切片 `&s[..n]`。
   - 内层循环用泛型或枚举分发替代 `dyn Trait` 以促成内联。
   - 可信键用 `FxHashMap`/`ahash` 替 SipHash；用 `.entry()` 或 `hashbrown::entry_ref` 免双查与键克隆。
   - 错误/panic 辅助函数标 `#[cold]` 保 I-cache 紧凑。

5. **削减 I/O 与同步开销。**

   - I/O 套 `BufReader`/`BufWriter`；循环外一次锁 `stdout()`；`read_line` 复用 `String`。
   - 数据并行用 `rayon`；缩锁粒度，热原子填充防伪共享，安全时用 `Relaxed`/`Acquire`/`Release` 替 `SeqCst`。

6. **调优构建与分配器。**

   - `[profile.release]`：`lto = "fat"`、`codegen-units = 1`，无需展开时 `panic = "abort"`。
   - 单机加 `RUSTFLAGS="-C target-cpu=native"`；CPU 密集型加 `cargo-pgo`。
   - 多线程高分配负载实测 `mimalloc` 或 `tikv-jemallocator`。

7. **逐项验证。** 隔离单改复测，无实测收益即回滚。

## 避坑

- **盲目 `#[inline(always)]`：** 撑爆 I-cache 反降速，须用 `cargo asm` 与基准验证。
- **过早 `unsafe`：** 安全迭代器与前置切片常追平 `get_unchecked`，仅在汇编证实残留越界检查后使用。
- **基准被优化消除：** 始终 `--release` 并用 `black_box` 包裹输入输出。
- **条件反射换锁：** Linux 下 `std::sync::Mutex` 基于 futex，仅图提速时先测再换 `parking_lot`。
