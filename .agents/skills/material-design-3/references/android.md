# Android 上的 Material 3

本参考适用于 Android 手机、平板、折叠屏、桌面窗口、小组件或 Wear UI 工作。

## 审慎选择运行时

### 手机和平板

Jetpack Compose Material 3 是新 Android UI 的主要实现。使用项目已支持的公开 `androidx.compose.material3` 组件和主题 API。Compose Material 2（`androidx.compose.material:material`）已弃用；当迁移属于当前工作范围时，遵循[官方迁移指南](https://developer.android.com/develop/ui/compose/designsystems/material2-material3)，不要将其作为附带 UI 修复的一部分。

基于 Views 的 Material Components for Android 对现有 View 屏幕仍然有效，但已处于维护模式。不要在一次小型视觉修复中把可工作的 View 流程迁移到 Compose。除非项目约束要求，否则不要仅仅为了匹配旧屏幕而用 Views 开始新功能。

### 其他 Android 界面

- Wear OS：使用 `androidx.wear.compose:compose-material3` 和 Wear 专属指南。手机 Material 组件不能替代圆形屏幕、旋钮输入或贴边 Wear 组件。
- 应用小组件：当 Glance 是既定小组件技术栈时，使用 `androidx.glance:glance-material3`。小组件能力比应用内 Compose 更窄。在 Android 17 上，目标 API 37 或更高的应用，其大量位图的 `RemoteViews` 更新可能被拒绝；请为受影响的小组件[验证不同尺寸变体中的图像使用](https://developer.android.com/about/versions/17/behavior-changes-17#memory-limit-widget)。
- 共享 Compose UI：参见 [Compose Multiplatform](compose-multiplatform.md) 了解源集、依赖映射和目标检查。

## 库映射

通过项目的版本目录或依赖管理解析版本。在添加或升级任何内容之前，确认当前发布版本。

| 用途 | 构件或 API 系列 | 说明 |
| --- | --- | --- |
| 手机/平板 Material 组件 | `androidx.compose.material3:material3` | 首选实现；稳定 API 与实验性 API 共存 |
| 窗口姿态与自适应信息 | `androidx.compose.material3.adaptive:adaptive` | 底层自适应原语 |
| 规范面板布局 | `androidx.compose.material3.adaptive:adaptive-layout` | 列表-详情和辅助面板脚手架 |
| 面板导航 | `androidx.compose.material3.adaptive:adaptive-navigation` | 导航器和可导航面板布局 |
| Navigation 3 自适应集成 | `androidx.compose.material3.adaptive:adaptive-navigation3` | 仅当应用已经使用或采用 Navigation 3 时使用 |
| 自适应导航套件 | `androidx.compose.material3:material3-adaptive-navigation-suite` 或已安装版本文档所述的当前后继者 | 根据窗口配置切换导航 UI；由于打包方式会演变，请核实坐标 |
| Wear Material 3 | `androidx.wear.compose:compose-material3` | Wear 专属 Material 3 Expressive 实现 |
| Glance 小组件主题 | `androidx.glance:glance-material3` | 适用 RemoteViews/Glance 约束 |
| Views Material 组件 | `com.google.android.material:material` | 维护模式；保留现有 View 应用并单独规划迁移 |
| 图标 | 将 Material Symbols 作为 Vector Drawable 资源下载 | `androidx.compose.material:material-icons-extended` 不再推荐或更新 |

Material Color Utilities 为动态配色方案提供支持。对于普通 Compose 应用，优先使用 `dynamicLightColorScheme`、`dynamicDarkColorScheme`、应用生成的配色方案或 Material Theme Builder 输出。仅当确实存在运行时颜色生成需求时，才使用更底层的颜色实用工具。

## 依赖门槛

编辑 Gradle 之前：

1. 检查版本目录、Compose BOM、Kotlin、Android Gradle Plugin、compile SDK、target SDK、minimum SDK 以及现有 opt-in。
2. 在官方参考文档中查找已安装版本对应的确切 API。
3. 优先选择满足需求的稳定 API。
4. 如果设计需要 alpha/实验性 API，将其隔离并说明稳定性代价。
5. 不要在不了解项目惯例的情况下，将单独固定版本的 Compose 构件与 BOM 混用。
6. 如果现有 Material 构件已提供某组件，不要为该组件再添加库。

对于已批准的升级，请更新现有目录或 BOM 声明，而不是添加第二条版本管理路径。使用 `platform("androidx.compose:compose-bom:<verified-version>")` 时，除非项目有意覆盖，否则保持 BOM 管理的 `androidx.compose.material3:material3` 不带版本号。BOM 只对齐版本；它不会添加库，也不会升级 Kotlin、AGP 或 SDK。

检查解析后的依赖图（例如针对应用受影响的 `debugRuntimeClasspath` 运行 `dependencyInsight` 检查 `androidx.compose.material3`）、AAR 元数据，以及所需 SDK 对应的官方支持 AGP。提高 `compileSdk` 本身不会改变 `targetSdk`，也不会让应用选择加入特定目标版本的运行时行为。参见[带日期的发布快照](sources.md#android-compose)。阅读发行说明了解行为变化和破坏源码的变更（例如 `1.5.0` 中 `Slider`/`RangeSlider` 重载的变化），编译受影响的变体，然后验证主题、焦点、覆盖层关闭、滚动和异步状态。保持版本变更是可回退的，并与无关样式工作分开。

## 主题架构

在应用根节点附近提供一次主题，并在其下消费角色。

```kotlin
@Composable
fun AppTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    dynamicColor: Boolean = true,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val colorScheme = when {
        dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && darkTheme ->
            dynamicDarkColorScheme(context)
        dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
            dynamicLightColorScheme(context)
        darkTheme -> AppDarkColorScheme
        else -> AppLightColorScheme
    }

    MaterialTheme(
        colorScheme = colorScheme,
        typography = AppTypography,
        shapes = AppShapes,
        content = content,
    )
}
```

将其视为一种模式，而不是要求重命名现有主题。

- 定义完整的浅色和深色回退主题。
- 在动态方案和回退方案中都保持语义状态颜色可访问。
- 在组件内部使用 `MaterialTheme.colorScheme`、`typography`、`shapes` 以及受支持的动效 API。
- 将可复用的应用专属角色放在一个小的显式扩展中，而不是在整个屏幕中散落字面颜色值。
- 不要在未审查差异的情况下，用生成的 theme 文件覆盖既有产品 token。
- 不要在已套用主题的容器上硬编码 `Color.White` 或 `Color.Black` 作为前景色。

## Compose 组件实践

- 优先使用 Material 组件，因为它们自带尺寸、语义、状态和主题集成。
- 将状态和事件从可复用视觉组件中提升出去。保持屏幕状态所有权与应用架构一致。
- 保留默认最小可交互尺寸。小图标可以位于 48dp 或更大的目标内。
- 使用组件 `Defaults` 工厂设置颜色、高度、形状、内边距和滚动行为。
- 通过公开参数和主题角色进行自定义。避免仅为修改一个 token 就复制 Material 组件实现。
- 在懒加载集合中使用稳定键，并在异构列表需要时保持内容类型稳定。
- 让加载覆盖层、Snackbar、面板和对话框由屏幕脚手架或状态持有者管理，而不是埋在叶子组件中。
- 对必须跨重建保留的用户可见瞬态状态，酌情使用 `rememberSaveable` 或状态持有者。
- 根据导航所有权处理预测性返回和面板返回行为；不要随意添加相互竞争的 `BackHandler`。

## Compose 加载与表单

- 将加载状态放在屏幕/状态持有者中，而不是放在无法协调重试、取消或陈旧数据的叶子 composable 中。
- 当内容结构已知时，优先使用能保持最终几何形状的骨架/布局占位符。
- 对聚焦型工作使用 `CircularProgressIndicator` 或 `LinearProgressIndicator`；当操作暴露真实比例时使用确定性进度。
- 刷新期间，如果陈旧内容仍值得信赖，保持其可见，并显示本地待处理指示器。
- 根据失败的规模和可恢复性，使用 `SnackbarHost`、内联错误内容或重试操作。
- 优先使用 `TextField`/`OutlinedTextField` 语义、`KeyboardOptions`、对应重载的键盘操作 API、`imePadding` 以及自动滚动到可见区域行为，而不是手工构建文本框。
- 酌情在状态持有者或已保存状态中保留非敏感草稿。将密码和机密排除在 `rememberSaveable` 和持久草稿之外。
- 使用字段 API 处理错误、支持文本和启用状态。在本地化无障碍标签或说明中传达必填字段，并在表单验证中强制执行；Compose Material 3 字段没有 `required` 参数。
- 使提交待处理状态具备幂等性，并在事件/状态边界阻止重复事件。
- 仅当 `AnimatedVisibility` 或尺寸动画保持阅读顺序，且不会导致聚焦字段或主要操作意外跳动时才使用。

关于下拉锚点、面板、对话框、指示器和基于状态的文本字段，参见 [Compose 实现配方](implementation-compose.md)；关于反馈方式选择，参见[加载模式](components-and-loaders.md)。

## Insets 与边到边

现代 Android UI 应按边到边设计。

- 通过应用现有的 Activity 设置启用边到边，常用方式是 `enableEdgeToEdge()`。
- 将边到边视为兼容性要求：Android 15 对目标 API 35 的应用强制执行，而在 Android 16 上，目标 API 36 的应用无法再选择退出。
- 在适当时候将背景和滚动内容绘制到系统栏后方。
- 使用相关的 `WindowInsets` 为关键文本、控件和手势目标留出内边距。
- 让点击和拖拽目标远离冲突的系统手势区域。
- 考虑状态栏、导航栏、显示挖孔、标题栏、折叠铰链和 IME。
- 当应用栏和脚手架默认值已经处理 insets 时，让它们继续处理。避免对父级和子级重复应用同一个 inset。
- 在需要时使用 `imePadding`、滚动到可见区域行为或脚手架调整尺寸，使聚焦字段和操作保持可见。
- 保持系统栏图标外观在实际背景上清晰可辨。

审查整个 modifier 链。inset 问题通常来自正确内边距被应用两次，或在错误层级被消费。

## 导航与应用结构

- 在视觉导航组件自适应时，保持顶层目的地稳定。
- 当 `NavigationSuiteScaffold` 的切换模型与应用匹配时使用它。
- 当信息架构适合时使用列表-详情或辅助面板脚手架；不要将无关内容强行放进面板。
- 在调整尺寸和配置变化期间，保留选中目的地和选中的详情。
- 在紧凑屏幕上，面板局部返回应先从详情/辅助内容返回，再离开当前目的地。
- 在展开屏幕上，避免出现无意义的空白面板；提供选择项、占位内容或有用的辅助状态。
- 不要把紧凑底部导航栏拉伸到平板或桌面窗口中。

## Compose 中的 Material 3 Expressive

当已安装版本支持时，相关公开 API 可包括 `MaterialExpressiveTheme`、Expressive 配色方案、`MotionScheme`、`MaterialShapes`、动画组件形状、按钮组、分段按钮、浮动工具栏、FAB 菜单，以及 Expressive 加载/进度组件。

请使用已安装版本的官方 API 参考。部分 API 可能需要 `@OptIn(ExperimentalMaterial3ExpressiveApi::class)`；其他 Expressive API 可能已经稳定。保持 opt-in 范围狭窄，不要在无必要时添加文件级 opt-in。

## 现有 Views

对于 Views 屏幕：

- 保持兼容 Material 3 的主题，例如合适的 `Theme.Material3.*` 系列。
- 使用 Material Components 控件和主题属性，而不是手工设置样式的 AppCompat 仿制品。
- 通过主题属性解析颜色，并使用应用已定义的形状外观/样式。
- 使用 Views insets API 处理边到边，避免将手动的状态栏内边距与自动 inset 处理混用。
- 保持 XML 资源所有权和样式继承关系。
- 将 Compose 互操作视为架构边界：设置组合策略、提供应用主题，并保持状态所有权明确。

由于 MDC-Android 处于维护模式，不要承诺在 Views 中提供新的 Compose 专属功能或 Expressive 对等能力。如果所需组件不可用，请选择受支持且可访问的组合方案，或提议单独划定范围的迁移。

### MDC-Android 1.14 中的 Expressive Views

MDC-Android 1.14 包含一套明确的基于 Views 的 Expressive 界面。对于运行在兼容版本上的现有 Views 应用，使用文档化的公开资源，而不是模仿 Compose 组件：

- `Theme.Material3Expressive.*` 主题系列；
- Expressive 列表、按钮和图标按钮样式、按钮组以及 FAB 样式；
- Expressive 顶部应用栏、`BottomNavigationView` 和导航轨道样式；
- Expressive 搜索、进度指示器和滑块样式；
- 强调字体比例（emphasized type scale）。

请查看每个组件在官方 MDC 文档和目录示例中的说明，因为该 API 基于样式/资源，并不会镜像 Compose 名称。升级到 MDC-Android 1.14 会将所需 `minSdkVersion` 提高到 23，还会改变工具链/依赖要求；不要把该迁移当作附带的设计依赖。该库现在处于维护模式，因此这套现有 Expressive 界面可以使用，但不再计划未来的功能对等。

## 性能

- 不要在组合过程中每帧创建对象，或在没有缓存/合适 API 的情况下执行颜色生成、图像解码或文本测量。
- 对大型集合优先使用懒加载容器，但不要在没有明确尺寸和交互模型时嵌套同方向懒加载滚动。
- 将动画形状和布局变更限制在局部。如果它们影响频繁重组的列表或复杂屏幕，请在代表性设备上验证。
- 避免大面积模糊阴影和分层半透明表面；它们会增加渲染成本，也会带来视觉噪声。
- 仅当任务涉及可度量的启动或交互性能时，才使用基线配置和宏基准测试。不要为视觉变更添加无关的性能测试。

## Android 验证

对于受影响的 UI，至少编译已更改模块，然后使用相关目标矩阵：

- 手机/平板：检查紧凑竖屏以及每个受影响的自适应窗口类别；测试边到边、IME、调整尺寸/旋转，以及支持时的触控和键盘/鼠标。
- Wear：检查支持的圆形/方形尺寸、边缘行为、旋钮/触控输入、相关时的氛围模式行为以及 Wear 导航。
- 小组件：检查每个支持的小组件尺寸和宿主主题、调整尺寸行为、截断，以及 Glance 交互/状态限制。
- 所有 Android 目标：检查相关的浅色/深色/动态颜色行为、字体缩放、长本地化文本、目标尺寸、可到达的加载/错误/选中/禁用/恢复状态，以及聚焦无障碍行为。

将设备/模拟器观察结果与编译成功或截图预览成功分开报告。
