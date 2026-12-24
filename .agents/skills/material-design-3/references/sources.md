# 官方来源与库状态

以官方 Material、Android Developers、AndroidX、Angular Material 和项目仓库为主要来源。版本与维护事实可能变化；在进行依赖工作之前，请刷新链接的发布/状态页面。

<a id="material-3-specification"></a>
## Material 3 规范

- [Material Design 3 主页](https://m3.material.io/)
- [入门](https://m3.material.io/get-started)
- [颜色角色](https://m3.material.io/styles/color/roles)
- [排版](https://m3.material.io/styles/typography/overview)
- [形状概览与原则](https://m3.material.io/styles/shape/overview-principles)
- [高度](https://m3.material.io/styles/elevation/overview)
- [动效](https://m3.material.io/styles/motion/overview)
- [交互状态](https://m3.material.io/foundations/interaction/states/overview)
- [布局概览](https://m3.material.io/foundations/layout/layout-overview/overview)
- [规范布局示例](https://m3.material.io/foundations/layout/canonical-examples/overview)
- [组件目录](https://m3.material.io/components)
- [Android Material 组件与容器](https://developer.android.com/design/ui/mobile/guides/components/material-overview)
- [Compose 卡片](https://developer.android.com/develop/ui/compose/components/card)
- [Compose Material 3 `ColorScheme` 表面角色](https://developer.android.com/reference/kotlin/androidx/compose/material3/ColorScheme)
- [Compose Material 3 卡片边框默认值](https://developer.android.com/reference/kotlin/androidx/compose/material3/CardDefaults)
- [Compose Material 3 按钮边框默认值](https://developer.android.com/reference/kotlin/androidx/compose/material3/ButtonDefaults)
- [Compose Material 3 描边文本字段默认值](https://developer.android.com/reference/kotlin/androidx/compose/material3/OutlinedTextFieldDefaults)
- [Compose Material 3 分隔线](https://developer.android.com/develop/ui/compose/components/divider)

组件目录是组件目的、解剖结构、变体、行为、无障碍以及按平台划分的实现可用性的权威来源。请查看具体页面，而不是假设平台对等。

Android 指南建议使用留白、对齐和排版等隐式容器对相关内容分组，并在可见边界有用时使用卡片或分隔线等显式容器。Material 组件为明确职责使用显式容器，而卡片代表一个连贯主题，并且仍是较大布局中的较小元素。表面容器颜色角色表达组件强调，但它们不能证明额外的结构包装层合理。官方指南没有定义数值化的容器与内容比例或通用嵌套上限，因此本技能的 `1:3` 预算和两层上限是从这些原则推导出的显式生产启发式规则，并非 Material 规范值。

Material 将 `outline` 定义为增加无障碍对比度的微妙边界角色，将 `outlineVariant` 定义为用于装饰性边界的较低强调实用角色。官方 Compose 描边组件暴露特定版本的边框 API、颜色、宽度和状态行为；使用已安装版本的默认值，而不是将任意边框当作布局装饰。分隔线是用于分组相邻列表或布局内容的细线，而不是通用表面框架。

<a id="android-compose"></a>
## Android Compose

- [Compose Material 3 发行说明](https://developer.android.com/jetpack/androidx/releases/compose-material3)
- [Compose Material 3 API 参考](https://developer.android.com/reference/kotlin/androidx/compose/material3/package-summary)
- [Compose Material 3 指南](https://developer.android.com/develop/ui/compose/designsystems/material3)
- [Compose BOM 映射](https://developer.android.com/jetpack/compose/bom/bom-mapping)和 [BOM `2026.11.01` POM](https://dl.google.com/dl/android/maven2/androidx/compose/compose-bom/2026.11.01/compose-bom-2026.11.01.pom)
- [Compose UI 发行说明](https://developer.android.com/jetpack/androidx/releases/compose-ui)和 [Compose Styles 状态](https://developer.android.com/develop/ui/compose/styles/styles-update)
- [Android Studio 与 AGP API 级别支持](https://developer.android.com/studio/releases#api-level-support)
- [Compose 下拉菜单](https://developer.android.com/develop/ui/compose/components/menu)、[对话框](https://developer.android.com/develop/ui/compose/components/dialog)、[底部面板](https://developer.android.com/develop/ui/compose/components/bottom-sheets)、[进度](https://developer.android.com/develop/ui/compose/components/progress)以及[下拉刷新](https://developer.android.com/develop/ui/compose/components/pull-to-refresh)
- [Material 2 到 Material 3 迁移](https://developer.android.com/develop/ui/compose/designsystems/material2-material3)
- [Compose 示例](https://github.com/android/compose-samples)
- [Material Components Android 仓库](https://github.com/material-components/material-components-android)
- [Material Components Android 发布](https://github.com/material-components/material-components-android/releases)

状态检查于 2026-11-29：

- Compose Material 3 `1.5.0` 于 2026-11-18 稳定。稳定构件包含 Expressive API，但 opt-in 按符号区分：`MaterialExpressiveTheme` 在 `1.5.0` 中稳定；`LoadingIndicator` 仍需要 `ExperimentalMaterial3ExpressiveApi`。参见[已发布源码](https://dl.google.com/dl/android/maven2/androidx/compose/material3/material3/1.5.0/material3-1.5.0-sources.jar)。
- BOM `2026.11.01` 映射到 Material 3 `1.5.0`、Adaptive `1.3.0` 和 Compose UI `1.13.0`。Compose UI 发行说明记录 Kotlin 2.2 编译器下限。Compose UI Android AAR 声明 `compileSdk` 37.1；仅 Material 3 Android AAR 声明 37.0。两者都声明 AGP 9.1.0 为其元数据下限，但这不是受支持的 SDK 工具链：Android 的 API 级别支持表列出 **API 37.1 对应 AGP 9.3.1**，37.0 对应 9.1.1。在选择工具链之前，同时检查**解析后的依赖图**和 SDK 支持表。
- Compose Material 2 已弃用。Compose Styles 在 Compose `1.13` 中仍为实验性，且 Material 3 Expressive 并不要求它；生产定制优先使用公开主题和组件 API。
- MDC-Android `1.14.0` 于 2026-05-13 发布；它包含 Expressive 主题/样式并将 `minSdk` 提高到 23。它处于维护模式，不再计划进一步功能发布。

将其视为带日期的快照，而不是固定版本。升级之前，请为使用方应用验证确切 API、解析后的构件和工具链。

<a id="compose-multiplatform"></a>
## Compose Multiplatform

- [Compose Multiplatform 发布与组件映射](https://github.com/JetBrains/compose-multiplatform/releases)
- [兼容性与版本](https://kotlinlang.org/docs/multiplatform/compose-compatibility-and-versioning.html)
- [平台特定 UI 行为](https://kotlinlang.org/docs/multiplatform/compose-platform-specifics.html)和[无障碍](https://kotlinlang.org/docs/multiplatform/compose-accessibility.html)

截至 2026-11-29，[Compose Multiplatform `1.12.2` 发布映射](https://github.com/JetBrains/compose-multiplatform/releases/tag/v1.12.2)列出基于 AndroidX `1.5.0-alpha22` 的 JetBrains Material 3 `1.12.0-alpha03`，以及 JetBrains Adaptive `1.3.0`。稳定的 Compose Multiplatform 发布并不意味着其映射的 Material 3 构件稳定，也不意味着它与 AndroidX `1.5.0` 匹配。

## Android Adaptive 与系统 UI

- [自适应应用中心](https://developer.android.com/develop/adaptive-apps)
- [自适应应用入门](https://developer.android.com/develop/adaptive-apps/guides/get-started-with-adaptive-apps)
- [窗口尺寸类别](https://developer.android.com/develop/adaptive-apps/guides/use-window-size-classes)和 [`FoldingFeature`](https://developer.android.com/reference/kotlin/androidx/window/layout/FoldingFeature)
- [`currentWindowAdaptiveInfoV2`](https://developer.android.com/reference/kotlin/androidx/compose/material3/adaptive/currentWindowAdaptiveInfoV2.composable)
- [自适应应做与不应做](https://developer.android.com/develop/adaptive-apps/guides/adaptive-dos-and-donts)
- [规范布局](https://developer.android.com/develop/adaptive-apps/guides/canonical-layouts)
- [自适应导航](https://developer.android.com/develop/adaptive-apps/guides/build-adaptive-navigation)
- [Compose Material 3 Adaptive 发行说明](https://developer.android.com/jetpack/androidx/releases/compose-material3-adaptive)
- [边到边设计](https://developer.android.com/design/ui/mobile/guides/layout-and-content/edge-to-edge)
- [Android 系统栏](https://developer.android.com/design/ui/mobile/guides/foundations/system-bars)
- [Android 16 目标行为变更](https://developer.android.com/about/versions/16/behavior-changes-16)和 [Android 17 目标行为变更](https://developer.android.com/about/versions/17/behavior-changes-17)
- [Android 布局基础](https://developer.android.com/design/ui/mobile/guides/layout-and-content/layout-basics)
- [内容结构](https://developer.android.com/design/ui/mobile/guides/layout-and-content/content-structure)

状态检查于 2026-11-29：

- Compose Material 3 Adaptive 稳定版：`1.3.0`，发布于 2026-08-12。
- Android 当前记录的宽度类别：compact、medium、expanded、large 和 extra-large。

## Android 无障碍

- [Compose 无障碍](https://developer.android.com/develop/ui/compose/accessibility)
- [Compose 无障碍 API 默认值](https://developer.android.com/develop/ui/compose/accessibility/api-defaults)
- [让应用更易访问](https://developer.android.com/guide/topics/ui/accessibility/apps)
- [在 Compose 中测试无障碍](https://developer.android.com/develop/ui/compose/accessibility/testing)

Android 指南要求触控交互目标至少为 48dp × 48dp。标准组件提供许多语义和尺寸默认值，但自定义组件仍需显式验证。

## Wear OS 与小组件

- [Wear Material 3 设计语言](https://developer.android.com/design/ui/wear/guides/get-started/design-language)
- [Wear Compose Material 3 API](https://developer.android.com/reference/kotlin/androidx/wear/compose/material3/package-summary)
- [Wear Compose 发行说明](https://developer.android.com/jetpack/androidx/releases/wear-compose)
- [Glance Material 3](https://developer.android.com/reference/kotlin/androidx/glance/material3/package-summary)和 [Glance 发行说明](https://developer.android.com/jetpack/androidx/releases/glance)

截至 2026-11-29，Wear Compose 稳定版为 `1.7.2`（2026-11-18），Glance 稳定版为 `1.2.0`（2026-08-26）。两者使用不同的构件和能力；不要推断手机/平板对等性。

## 颜色与设计工具

- [Material Theme Builder](https://material-foundation.github.io/material-theme-builder/)
- [Material Color Utilities](https://github.com/material-foundation/material-color-utilities)
- [Material Symbols](https://fonts.google.com/icons)
- [Material 3 Design Kit](https://m3.material.io/get-started)

生成的调色板和设计套件只是起点。在实际应用中审查品牌、语义状态颜色、对比度、本地化和组件状态。

## Material Web

- [Material Web 仓库](https://github.com/material-components/material-web)
- [Material Web 介绍](https://material-web.dev/about/intro/)
- [Material Web 组件文档](https://material-web.dev/components/button/)
- [Material Web 主题](https://material-web.dev/theming/material-theming/)
- [Material Web 颜色](https://material-web.dev/theming/color/)
- [Material Web 发布](https://github.com/material-components/material-web/releases)
- [Angular Material](https://material.angular.dev/)
- [Angular Material 主题](https://material.angular.dev/guide/theming)

状态检查于 2026-11-29：

- `@material/web` 仓库处于维护模式，等待新的维护者。观察到的最新 GitHub 发布：`2.5.0`（2026-07-15）。
- Material Web 实现 Material 3 Web Components。不要假设它提供 Android Expressive 目录或 API。
- Angular Material 的主题系统基于 Material Design 3。[Angular Material `22.3.0`](https://github.com/angular/components/releases/tag/v22.3.0) 发布于 2026-11-18；请匹配 Angular 版本和项目的迁移计划。

旧版 `material-components-web` 和 `material-components-web-react` 仓库已归档，不应用于新工作。

## 通用 Web 无障碍

- [WCAG 2.2](https://www.w3.org/TR/WCAG22/)
- [WCAG 2.2 非文本对比度](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast)
- [WCAG 2.2 焦点可见](https://www.w3.org/WAI/WCAG22/Understanding/focus-visible)和[焦点不被遮挡（最低）](https://www.w3.org/WAI/WCAG22/Understanding/focus-not-obscured-minimum.html)
- [WCAG 2.2 焦点外观](https://www.w3.org/WAI/WCAG22/Understanding/focus-appearance)
- [ARIA 编写指南](https://www.w3.org/WAI/ARIA/apg/)
- [Web 焦点指南](https://web.dev/articles/style-focus)
- [减少动态效果](https://developer.mozilla.org/en-US/docs/Web/CSS/@media/prefers-reduced-motion)

当原生 HTML 能提供所需语义和行为时，请使用它。ARIA 补充原生语义；它本身不能修复不合适的交互模型。

关于边框相关无障碍，WCAG 2.2 AA 要求：当视觉边界或状态线索是识别控件所必需时，其对比度至少达到 `3:1`。焦点可见（2.4.7）属于 A 级，因此也是 AA 符合性的要求。焦点不被遮挡（最低，2.4.11）属于 AA 级：作者创建的内容不得完全隐藏获得焦点的组件。`2px` 周界面积和 `3:1` 的聚焦到未聚焦变化属于焦点外观（2.4.13，AAA 级）；请将它们作为稳健的作者提供焦点目标，而不是 AA 要求。

## 来源政策

当来源相互冲突时：

1. 对于代码可用性，使用已安装库的 API 及其匹配的带版本参考。
2. 对于设计意图和平台可用性，使用当前 Material 组件页面。
3. 对于 Android 平台、自适应、insets 和无障碍行为，使用 Android Developers。
4. 对于维护状态，使用库的官方仓库。
5. 将博客文章、演示、截图、社区包装器和生成示例视为次要证据。

当决策依赖实验性或维护状态时，记录发布渠道和访问日期。如果 [Android CLI 文档命令](https://developer.android.com/tools/agents/android-cli/commands/docs)已经可用，可以使用 `android docs search` 和 `android docs fetch` 搭配返回的 `kb://` URL，作为访问官方 Android 文档的可选路径。它们不能替代解析后的库 API，本技能也不要求使用该 CLI。
