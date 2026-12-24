---
name: material-design-3
description: 设计、实现、评审或升级 Material 3 与 Material 3 Expressive UI。适用于 Android、Compose Multiplatform 或 Web 上的 Material You、M3 组件与令牌、自适应布局、加载态与页面状态。非 Material UI 勿用，除非明确要求迁移至 Material。
---

# Material Design 3

围绕用户任务与目标平台惯例构建。使用 Material 角色、组件与交互状态；仅在能提升层级或反馈时引入 Expressive 表现力。

## 流程与精度契约

1. **检查。** 明确目标平台、source set 与受影响宿主、实际解析的 Material 库、现有主题/导航、主任务/主操作及可达状态。除非要求改动，保持原有产品辨识度与架构。
2. **选型。** 确定组件变体、自适应行为与状态。核对官方组件指南与已安装的精确公开 API（含 opt-in）。Expressive 不必然依赖 alpha，稳定版产物也可能含实验性符号。必要时选官方支持的等价方案或说明权衡。依赖升级、发布通道切换与 Views 迁 Compose 须单独明确立项。
3. **实现。** 先搭层级与布局，再补语义、交互、焦点、insets 与状态恢复。无产品或无障碍刚需勿覆盖默认令牌与组件行为，勿将库内部默认值拷进业务代码。
4. **验证。** 在对应尺寸与输入方式下实测受影响流程与状态。清晰区分官方设计指南、版本相关的库默认值，以及本技能的生产经验法则。

## 参考路由

先选平台，再按需仅读相关决策参考。

| 平台 | 必读 |
| --- | --- |
| Android 手机/平板 Compose、Views、Wear OS、Glance 小组件 | [Android](references/android.md)；用目标专属产物，勿默认套用手机 Compose API。 |
| 共享 Compose UI | [Compose Multiplatform](references/compose-multiplatform.md)；核验 source set、解析出的 JetBrains API 与受影响宿主。 |
| HTML、Material Web、Angular Material 等 Web 框架 | [Web](references/web.md)；勿假设与 Android Expressive 特性对等。 |

| 决策维度 | 必读 |
| --- | --- |
| 层级、容器化、色彩、排版、形状与深度 | [设计基础](references/design-foundations.md)、[样式令牌](references/style-tokens.md) |
| 按钮、导航、输入、菜单、弹窗与面板 | [组件决策](references/component-specs.md)；仅在平台匹配时用 [Android Jetpack Compose](references/implementation-compose.md) 或 [Web](references/implementation-web.md) 范例，否则遵循所选平台参考；改造 Android 片段前先核验共享 API。 |
| 加载、进度、刷新、空/错态与重试 | [加载与页面状态](references/components-and-loaders.md) |
| Expressive 适用时机与用法 | [Expressive](references/expressive.md) |
| 窗口、折叠屏、无障碍、键盘与焦点 | [自适应与无障碍](references/adaptive-accessibility.md) |
| 版本、依赖升级或源码核查 | [官方信源](references/sources.md)；改依赖前先刷新版本敏感信息。 |
| 终审 UI | [反模式](references/anti-patterns.md) |

## 设计默认准则

- 主操作与导航清晰。先用对齐、间距与排版分组，再加容器；避嵌套卡片与重复描边。[容器预算](references/design-foundations.md#containment-budget)仅作评审启发，非 Material 硬性规范。
- 用语义前景色/背景色配对与组件默认行为；色调层级优于装饰阴影。保留功能性边框、焦点指示与选中提示，勿为克制而删减，勿单靠颜色传意。默认纯色主题表面，不用毛玻璃、发光、模糊或渐变；确需系统/媒体透明时须局部化并给可读回退。
- 锚定命令用菜单，字段选值用下拉框或原生等价物，短时阻塞决策用弹窗，上下文任务用面板（sheet），复杂流程用全屏。确保模态焦点、关闭与恢复行为明确可控。
- 覆盖可达交互与页面状态：按下、聚焦、悬停、选中、禁用、加载、刷新、空态、错误、离线与成功（按需）。刷新时不阻断有效内容，进度真实，布局稳定，草稿可恢复；在状态边界防重复提交。
- 常规流程保持克制。仅在关键时刻或状态切换时用 Expressive 形状、字型、色彩或动效；保持标签与触控目标稳定，减弱动效时语义不丢。

## 验证与交付

仅通过编译不算视觉验证。实现任务须跑最小相关的构建、lint 或框架检查；共享改动尽可能编译各受影响目标。可见改动须用真实内容在对应宿主与窗口尺寸下实测：Android 手机/平板含紧凑屏及其他受影响尺寸分级，Wear、小组件、桌面与 Web 覆盖对应目标场景。

- 核查触控目标（Android 48dp）、对比度、可见焦点、键盘与辅助技术、长本地化文案、字号缩放、深色与动态取色（如适用）及减弱动效。
- 实测加载到成功/失败、重试、空态及过期数据态（如适用）；校验浮层焦点与关闭，检查 insets、IME 遮挡、滚动、缩放与状态连续性。
- 交付汇报：实际解析的库与 opt-in、层级与自适应决策、已核查的无障碍与系统行为、实际执行的检查项，以及实际观测的宿主/视口。明示未验证项，勿仅凭依赖或单张截图推断 Expressive、无障碍或视觉正确。
