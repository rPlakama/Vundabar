# Compose Multiplatform 中的 Material 3

先确定哪些目标共享 UI，哪些只共享业务逻辑。将本指南应用于拥有共享 Compose UI 的源集；原生屏幕请使用对应平台的指南。

## 依赖与 API 可用性

- 对照 [Compose Multiplatform 发布映射](https://github.com/JetBrains/compose-multiplatform/releases)，检查共享源集中解析出的 `org.jetbrains.compose.material3:material3` 或项目别名。单独检查 Adaptive 和导航。`androidx.compose.*` 导入并不能证明 AndroidX/JetBrains API 对等，Android Compose BOM 也不会为 JetBrains 构件指定版本。
- 在共享源集中以及受影响的目标上验证每个所需组件和 opt-in。在验证之前，将 [Jetpack Compose 配方](implementation-compose.md)视为 Android 示例。如果某个 Expressive 组件不可用，请用受支持的 Material 3 变体保留其操作和语义。

## 共享 UI 与平台边界

- 将可移植的主题、状态、组件和资源保留在 `commonMain` 或项目现有的共享 UI 源集中。将 Android `Context`、系统栏 API 以及 `dynamicLightColorScheme(context)` / `dynamicDarkColorScheme(context)` 留在 Android 宿主边界。提供共享的浅色/深色方案，仅在支持处注入平台颜色。
- 使用受支持的自适应 API 或共享尺寸约束。当公共 API 无法提供时，让宿主提供姿态、安全区域或系统集成。让返回/Escape、IME 和焦点匹配宿主，而不是在所有平台模拟 Android。
- 编译受影响的目标，而不仅是 Android。检查桌面端上的调整尺寸、键盘和指针；移动端上的安全区域、旋转、键盘和屏幕阅读器；如果 Compose 以 Web 为目标，则检查浏览器行为。报告已构建的目标与已观察到的行为。参见[兼容性与平台来源](sources.md#compose-multiplatform)。
