# Compose Material 3 实现配方

这些模式针对 `androidx.compose.material3:material3` `1.5.0`。在复制之前，检查你已安装版本中的签名和 opt-in。代码片段省略了导入和应用自有的状态持有者；关于版本和工具链检查，请使用[来源链接](sources.md#android-compose)。

## 只读暴露式下拉菜单

对于提交单个值的字段，使用 `ExposedDropdownMenuBox`，不要用于独立命令。提升选中值；保持展开 UI 状态为局部状态。本示例假设显示字符串唯一；真实选项请使用稳定 ID，并将标签本地化。

```kotlin
@Composable
fun SortField(selected: String, options: List<String>, onSelect: (String) -> Unit) {
    var expanded by remember { mutableStateOf(false) }
    ExposedDropdownMenuBox(expanded = expanded, onExpandedChange = { expanded = it }) {
        OutlinedTextField(
            value = selected,
            onValueChange = {},
            readOnly = true,
            singleLine = true,
            label = { Text("Sort by") },
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = expanded) },
            modifier = Modifier.menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
        )
        ExposedDropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            options.forEach { option ->
                DropdownMenuItem(
                    text = { Text(option) },
                    modifier = Modifier.semantics { this.selected = option == selected },
                    onClick = {
                        expanded = false
                        onSelect(option)
                    },
                )
            }
        }
    }
}
```

对于可编辑建议，请在合适的锚点上使用 `PrimaryEditable` 和 `SecondaryEditable`，保持 IME 焦点，并区分搜索词和选择结果。操作菜单请改用 `DropdownMenu`。验证长标签、返回/Escape、键盘选择，以及宣布的标签和选中状态；在应用选项行中保留清晰的视觉选中提示。

## 模态底部面板

使用一个由屏幕拥有的可见性状态；仅在打开时将面板托管在组合中。在 `1.5.0` 中，`ModalBottomSheet` 和 `rememberBottomSheetState` 需要 `ExperimentalMaterial3Api`。这个两停靠点示例适用于关闭时永远不需要确认的短任务。

```kotlin
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FilterSheet(open: Boolean, onClosed: () -> Unit) {
    if (!open) return
    val sheet = rememberBottomSheetState(
        initialValue = SheetValue.Hidden,
        enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded),
    )
    val scope = rememberCoroutineScope()
    ModalBottomSheet(onDismissRequest = onClosed, sheetState = sheet) {
        TextButton(onClick = {
            scope.launch {
                sheet.hide()
                if (!sheet.isVisible) onClosed()
            }
        }) { Text("Close filters") }
        // Screen-owned filter content goes here.
    }
}
```

使 `onClosed` 具备幂等性。如果部分展开有帮助，请启用它并在每个停靠点测试可达内容/操作。不要把唯一的退出方式隐藏在可滚动内容下方。检查大字体、横屏、关闭后的焦点、手势导航以及 IME/inset 处理；避免重复内边距。

如果未保存更改需要确认，不要把 `onDismissRequest` 作为唯一守卫：面板可能已经隐藏。在存在未保存更改时，使用 `ModalBottomSheetProperties(shouldDismissOnBackPress = false, shouldDismissOnClickOutside = false)` 和 `sheetGesturesEnabled = false` 禁用内置关闭；隐藏现已无效的拖拽手柄。提供一个可见的 Close 或 Cancel 操作，在隐藏或移除面板**之前**请求确认。如果返回也应请求确认，请在相应宿主中将其路由到同一个决策流程，并验证它不会退出底层屏幕。如果面板无法支持可靠的退出流程，请选择对话框或全屏。

## 对话框

对于简短的阻塞性决策，使用 `AlertDialog`。为确认操作提供具体标签，并将两条关闭路径都路由到状态所有者。在生产环境中本地化标签。

```kotlin
@Composable
fun DiscardDraftDialog(onKeepEditing: () -> Unit, onDiscard: () -> Unit) {
    AlertDialog(
        onDismissRequest = onKeepEditing,
        title = { Text("Discard draft?") },
        text = { Text("Your unsaved changes will be lost.") },
        confirmButton = { TextButton(onClick = onDiscard) { Text("Discard") } },
        dismissButton = {
            TextButton(onClick = onKeepEditing) { Text("Keep editing") }
        },
    )
}
```

让调用方在决策解决后移除对话框。如果确认操作异步提交，请在状态所有者处拦截重复提交，失败时保留输入，并在同一上下文中提供恢复方式。仅当内置插槽无法表达该交互时才使用 `Dialog`；自行提供尺寸、内容表面、标签和焦点行为。如果触发器已消失，将焦点恢复到触发器或合理的后继控件。

<a id="loading-refresh-and-fields"></a>
## 加载、刷新与字段

- 确定性工作：`LinearProgressIndicator(progress = { fraction.coerceIn(0f, 1f) })`，其中 `fraction` 来自真实工作量。不确定工作时省略 `progress`。仅当 Expressive 合适且项目接受 `1.5.0` 中对 `ExperimentalMaterial3ExpressiveApi` 的 opt-in 时，才使用 `LoadingIndicator()`；稳定的圆形指示器是回退方案。请逐项检查波浪变体，而不是假设构件的稳定渠道保证它们存在。
- 刷新：用 `PullToRefreshBox(isRefreshing = refreshing, onRefresh = onRefresh)` 包裹现有可滚动内容。根据真实请求更新 `refreshing`，对刷新事件去重，并保持之前的数据/滚动位置不变。在需要处提供可访问的非手势路径。
- 新的非敏感字段：在支持处考虑使用 `rememberTextFieldState()` 和基于状态的 `TextField`/`OutlinedTextField` 重载。使用 `InputTransformation` 应用用户输入约束，使用 `OutputTransformation` 实现仅显示格式化。保留标签、`isError` 和本地化的支持文本；不要将可工作的基于值的表单作为纯外观变更迁移。
- 密码：`rememberTextFieldState()` 使用可保存状态，并会保存已输入文本。使用具有不可保存状态的合适安全控件，例如 `val password = remember { TextFieldState() }` 并传给 `SecureTextField(state = password, ...)`。掩码不是存储策略；将机密排除在 `Bundle`、草稿和日志之外。
- 检查 TalkBack 标签、错误宣布、IME 下一步/完成、非敏感草稿恢复以及重复提交。
