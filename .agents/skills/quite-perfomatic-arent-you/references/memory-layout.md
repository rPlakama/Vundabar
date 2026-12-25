# Memory Layout, Struct Packing & Data Representation

缓存未命中与类型膨胀是 Rust 内存占用的第一源头。先缩小热类型与长生命周期集合的每元素字节数，再谈算法微调。

## 1. 审计类型体积与对齐填充
- 用 nightly 查看精确字段布局与填充字节：
  ```sh
  RUSTFLAGS="-Z print-type-sizes" cargo +nightly check --release
  ```
- 对关键热结构体添加编译期体积断言，防止后续加字段静默膨胀（例如跨过 64B 缓存行边界）：
  ```rust
  const _: () = assert!(std::mem::size_of::<MyHotRecord>() <= 64);
  ```
- `#[repr(C)]` 或 FFI 结构体按字段对齐从大到小排列（`u64` → `u32` → `u16` → `u8`/`bool`）；Rust 默认 `repr(Rust)` 会自动重排，但嵌套结构体与枚举仍会受最大变体拖累。

## 2. 零成本 Niche 优化
- 用 `NonZeroU32` / `NonZeroU64` / `NonZeroI64` 替代 `i64` ID 字段，使 `Option<NonZeroI64>` 保持 8 字节（而非 16 字节）。
- `Option<Box<T>>`、`Option<NonNull<T>>`、`Option<&T>` 均利用空指针 niche，不额外占判别式字节。
- 热路径 ID/索引在明确小于 40 亿时用 `u32`（4B）替代 `usize`/`i64`（8B）。

## 3. 缩减容器与字符串头开销
| 场景 | 常规写法（堆/头开销） | Memorymaxxing 替代 |
| :--- | :--- | :--- |
| 只读切片 / 冻结数据 | `Vec<T>`（24B 头 + 多余 capacity） | `Box<[T]>`（16B 头，0 多余 capacity，`.into_boxed_slice()`） |
| 只读字符串 | `String`（24B 头 + 多余 capacity） | `Box<str>`（16B）或共享只读 `Arc<str>`（多处引用零拷贝） |
| 短字符串（标签/语言码/扩展名） | `String`（每次 1 次堆分配） | `CompactString` / `SmolStr`（≤24B 内联，0 堆分配） |
| 小数组（通常 0–4 元素） | `Vec<T>` | `SmallVec<[T; 4]>` 或 `ThinVec<T>`（空集合仅 8B） |
| 重复路径/目录/标签 | 每条记录存多份 `String`（如 `abs_path`/`rel_path`/`abs_key`） | 字符串驻留池（`u32` Symbol ID）或存 1 份 `Arc<str>` + 偏移 |

## 4. 枚举装箱与冷热分离
- 开启/关注 `clippy::large_enum_variant`：若某个罕见变体（如错误详情、完整元数据）比其他变体大 128B+，用 `Box<BigVariant>` 装箱，避免整个 `Vec<MyEnum>` 为最差情况买单。
- **冷热分离（Hot/Cold Splitting）**：热遍历只读 `id`/`sort_key`/`flags`，将长 `overview`/`metadata_json` 拆到 `Option<Box<ColdMeta>>` 或并行数组（SoA）。
- **SoA（Struct of Arrays）**：批量过滤、排序、向量化扫描时，用多个紧密 `Vec<u32>` / `Vec<f32>` 替代 `Vec<FatStruct>`，最大化单缓存行有效载荷。
