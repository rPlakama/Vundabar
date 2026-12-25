# Tokio Async, WASM Linear Memory & Web Shell Memorymaxxing

服务端异步任务、WASM 模块与浏览器前端各有独特的内存陷阱，必须端到端协同治理。

## 1. Tokio Async `Future` 帧体积与有界并发
- **大 `Future` 状态机膨胀**：
  - `async fn` 中跨 `.await` 存活的所有局部变量都会被编译进同一个状态机枚举；`match` 分支内联多个巨型子 `Future`（如 Watch 扫描 + Read 扫描）会让外层 `Future` 体积取最大值并常驻 task 分配中。
  - 启用/检查 `clippy::large_futures`，对扫描器、批处理任务、冷路径分支使用 `Box::pin(sub_future())` 拆分帧体积，并在 `.await` 前主动 `drop(large_buf)`。
- **全局 `Semaphore` 限制重负载并发**：
  - Tokio `spawn_blocking` 池默认最多 512 线程；若每个 HTTP 请求直接 `spawn_blocking` 解压 RAR、渲染 PDF/DjVu、跑 `ffmpeg` 提取字幕/雪碧图，突发 20 个请求即可瞬间吃掉 1–2 GiB 内存。
  - 在 `AppState`（或全局单例）上持有共享 `Arc<Semaphore>`（而非函数内局部变量！），对重型任务分级限流（如：扫描 1–2、PDF/归档渲染 2–4、翻译任务 2、trickplay/字幕提取 2）。
- **避免按任务重复建客户端**：复用 `AppState` 共享的 `SafeHttpClient` / 连接池，不要在每个后台 task 里反复 `Client::new()` 创建独立 TLS 会话池与连接缓冲。

## 2. WASM（`wasm32-unknown-unknown`）线性内存红线
- **铁律**：WebAssembly 线性内存只能 `memory.grow`，**永不缩容归还浏览器**。一次 40 MiB 的临时峰值会让整个标签页永久多占 40 MiB。
- **规避策略**：
  - 图像处理（如取色 `dominant_seed_from_rgba`）必须在 JS 侧先用 `OffscreenCanvas` 缩放到 `<= 128×128` 或 `256×256` 再拷贝进 WASM。
  - 高频滚动/布局计算（60fps）避免每次 `new Float64Array` + `JSON.stringify`/`JSON.parse` 往返；复用预分配的 typed array 或在 WASM 侧仅保留紧凑状态，按脏标记更新。
  - 发布产物配合 `wasm-opt -Oz` 与 `wee_alloc`/默认 `dlmalloc` 实测，守住 bundle gzip 体积上限与线性内存上限。

## 3. Web Shell & 媒体阅读器内存回收
- **GPU/解码位图显式释放**：
  - `OffscreenCanvas` / `ImageBitmap` 淘汰或切换页面时必须显式调用 `bitmap.close()`；确保外部持有者（如 `lastDrawn`）不会在 ring 淘汰后悬空引用已关闭的 `ImageBitmap`（可将当前显示页 pin 住或引用计数保护）。
  - 所有 `URL.createObjectURL(blob)` 必须在退出视口/卸载时配对 `URL.revokeObjectURL(url)`。
- **Webtoon / 长图模式视口回收**：
  - 绝不把 100+ 页的已解码 `<img>` 与 `blob:` URL 全部常驻 DOM 到 `destroy()`；仅在当前视口前后窗口（如 `[first - 4, last + 6]`）内挂载 `img.src`，滑出窗口时清空 `img.removeAttribute('src')` 并 revoke 对应 `blob:` URL，保留容器固定高度占位防滚动跳动。
  - 禁止主线程预取与 Worker 预取对同一页发两次网络请求（统一由一处拉取并复用缓存）。
- **SPA 缓存与全局 `Map` 上限**：
  - Keep-Alive Tab 缓存、滚动位置表（`scrollPositions`）、动态样式表缓存（`cssCache` / `adoptedStyleSheets`）必须全部设置 **LRU 上限** 并在登出/账号切换时清空。
  - 脱离 DOM 的节点注册表优先用 `WeakMap` / `WeakRef` 或在 `onDispose` 立即移除，避免 DOM 子树泄漏。
