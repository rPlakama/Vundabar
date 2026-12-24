# Material 3 风格 Token

在选择或审查 token 时使用本参考，而不是将其作为要粘贴到每个组件中的数值表。从[官方样式与组件来源](sources.md#material-3-specification)和已安装库的公开默认值开始。

## 颜色与表面角色

| 意图 | 优先 | 避免 |
| --- | --- | --- |
| 应用画布与嵌套强调 | `surface` 和合适的 `surfaceContainer*` 角色；默认内容使用 `onSurface`，次要内容使用 `onSurfaceVariant` | 降低整个容器的不透明度，或将 `surfaceContainerHighest` 当作必需的包装层 |
| 主要操作与强调内容 | 组件默认的 `primary` / `onPrimary`，或较低强调容器使用 `primaryContainer` / `onPrimaryContainer` | 在种子色上硬编码白色文本，或在角色对之间任意交换 |
| 次要强调与选择 | 从组件的选中角色开始；使用 secondary 或 tertiary 配对实现有意设计的强调 | 将 tertiary 用作通用的选中/成功颜色，或仅用色相作为选中线索 |
| 必要边界、轻度分隔 | 当组件需要有意义边界时使用 `outline`；低强调分隔使用 `outlineVariant` | 让未聚焦轮廓、焦点环和验证错误具有相同处理；为极简主义移除必要边界 |
| 错误与反向表面 | 在组件使用处使用 `error` / `onError`、`errorContainer` / `onErrorContainer`，以及 `inverseSurface` / `inverseOnSurface` | 将 error 用作装饰性强调，或假设反向表面在浅色主题中只是黑色 |

保留完整的浅色和深色方案；单独测试动态颜色，而不要假设自定义前景与之匹配。对于应用专属的成功或警告角色，集中定义配对，并将颜色与文本或图标结合使用。检查状态层在实际背景上的合成效果（尤其是选中 + 聚焦），而不只是底层色块。在发明不透明度或叠加两种效果之前，先使用组件的 ripple、状态层和焦点处理。

## 形状、字体与间距

- Compose Material 3 `1.5.0` 基础圆角比例包括 none `0dp`、extra small `4dp`、small `8dp`、medium `12dp`、large `16dp`、extra large `28dp` 和 full（相对于尺寸）。源码还包含增加的 large `20dp`、增加的 extra large `32dp` 以及 extra-extra large `48dp`。这些是带版本的参考值，**不是**对主题化组件的覆盖值，也不是 Web 转换表。优先使用公开的 `MaterialTheme.shapes` 和组件默认值。
- 仅在组件系列要求时使用 full 形状，不要将其作为卡片、字段和面板的默认形状。对于相连控件，保持相邻圆角在视觉上兼容；使用 start/end 而非 left/right，让方向遵循区域设置。将 ripple/内容裁剪到预期形状，同时不要缩小命中目标或裁剪焦点。
- 将形状变化视为对真实按下、选择或展开的反馈。区分大型展示/编辑形状与常规重复项形状。在无动效情况下提供相同的状态信息。
- 根据职责选择 Material 字体角色：display/headline 用于层级，title 用于标识，body 用于阅读，label 用于控件。仅在可用且合理时使用强调变体；不要通过将所有标签加粗来模拟它。在组件允许处让长标签增长或换行。
- 使用现有布局节奏（通常是带 4dp 半步长的 8dp 网格）；组件内边距、insets、文本度量和命中目标优先。不要仅为适应网格而量化它们。

## 深度与状态

- 色调高度和阴影是分开的：使用语义表面层级或组件的色调行为表达层级；仅在真实重叠或组件指定状态时使用阴影。高强调容器不会自动需要阴影。
- Compose Material 3 `1.5.0` 的高度级别 L0–L5 映射为 `0`、`1`、`3`、`6`、`8`、`12dp`。这些不是 CSS 阴影配方。例如，填充卡片拖动时的高度是 L3，而不是 elevated 卡片的 L4；在代码中让 `CardDefaults` 选择变体/状态值。
- 当默认焦点指示器和默认描边组件边框承载交互线索时，保留它们。不要在库的焦点环上再叠加额外焦点环，或用微妙的悬停式色调替换它。在实际布局中测试裁剪、重叠和对比度。
