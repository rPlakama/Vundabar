# Material 3 组件决策

根据交互来选择组件，而不是根据外观轮廓。先从链接的 Material 规范了解解剖结构、变体和平台可用性。除非产品需求证明有必要，否则保留默认尺寸、形状、颜色和状态层。

| 用户意图 | 使用 | 避免 / 检查 |
| --- | --- | --- |
| 执行命令 | [按钮](https://m3.material.io/components/buttons/overview)；主要完成操作使用填充按钮，替代操作使用较低强调。 [分段按钮](https://m3.material.io/components/split-button/overview)将默认命令与相关变体分开。 | 不要用 chip 作为主要提交操作，也不要在没有有意义默认操作时使用分段控件。为仅图标操作提供无障碍名称。 |
| 快速到达频繁使用的屏幕操作 | 当稳定的屏幕级优先级足以证明合理时使用 [FAB](https://m3.material.io/components/floating-action-button/overview)。 | 不要仅为了样式而用 FAB 重复主要操作，也不要让 FAB 遮挡滚动内容或输入法（IME）。 |
| 选择一个同级目的地或视图 | 顶层目的地使用[导航栏](https://m3.material.io/components/navigation-bar/overview)或[导航轨道](https://m3.material.io/components/navigation-rail/overview)；同一目的地内的同级视图使用[标签页](https://m3.material.io/components/tabs/overview)。 | 不要把破坏性操作放进导航。布局变化时保持选中目的地和返回栈稳定。 |
| 浏览统一内容项或离散主题 | 可比较的行使用[列表](https://m3.material.io/components/lists/overview)；当某个主题需要独立边界或内容布局时使用[卡片](https://m3.material.io/components/cards/overview)。 | 避免嵌套卡片和每一行都有装饰性描边。不要在一个模糊不清的表面上堆叠多个相互竞争的点击目标。 |
| 在表单中设置单个值 | 少量可见选项使用只读[暴露式下拉菜单](https://m3.material.io/components/menus/overview)或单选按钮组。使用可编辑组合框提供可搜索建议；区分已输入文本和已提交值。 | 不要把操作菜单改造成表单字段、隐藏标签，或打开用户无法通过返回/Escape 关闭的弹出窗口。 |
| 显示与控件或行关联的操作 | 锚定[菜单](https://m3.material.io/components/menus/overview)。使用简短、可见的命令名称；在适当时将焦点返回锚点。 | 不要在没有必要时重复触发器的主动作；不要用对话框承载快速、非阻塞的命令。 |
| 确认短暂的阻塞性决策 | [基础对话框](https://m3.material.io/components/dialogs/overview)，使用与后果相关的标题/操作以及清晰的取消路径。如果必须成功的操作失败，保持对话框打开并在其中显示错误。 | 不适用于冗长的多步骤表单；不要用泛泛的“确定”确认破坏性操作。仅当原因明确时才禁用确认（例如缺少必选项或正在提交）。 |
| 打开上下文相关任务或更多选项 | 当背景必须不可交互时使用[模态底部面板](https://m3.material.io/components/bottom-sheets/overview)；仅当故意允许背景交互时使用标准面板。在宽布局中，如果锚定菜单或对话框更适合任务，可考虑使用它们。 | 不要把必要操作困在 IME 下方，不要让拖拽手柄成为唯一退出方式，也不要在堆叠面板中放置复杂的多步骤工作流程。 |
| 提供短暂、非阻塞的反馈 | 简短状态或撤销使用 [Snackbar](https://m3.material.io/components/snackbar/overview)；对于用户绝不能错过的错误或操作，使用持久的内联消息。 | 不要把唯一的恢复路径放在超时提示中，也不要将相同消息排队。 |

对于表单字段，保留持久标签、支持文本和可发现的错误。立即生效的二元设置使用开关，独立选项使用复选框，互斥选项使用单选按钮。关于异步行为，参见[加载与屏幕状态](components-and-loaders.md)；关于接线方式，参见 [Compose](implementation-compose.md) 和 [Web](implementation-web.md)。
