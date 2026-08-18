# 开箱即得的协议行为

以下这些全部由投影推导得出。它们一行代码都不用写——也正因如此，最容易被忽略。

## 可操作性与模态链

打开一个模态会改变 Agent 可以操作哪些窗口。Purview 会重新计算 `operableWindowIds`，并**把被阻塞窗口的工具从 `tools/list` 中移除**：这是"该窗口当前不可用"最明确的信号。

```rust
let confirm = win.open_modal("Confirm");   // window-modal: blocks its owner
let alert   = app.open_app_modal("Alert"); // app-modal: collapses to its own tree
confirm.close();                           // operability is restored
```

| 打开方式 | 对可操作集合的影响 |
| --- | --- |
| `app.open(..)` | 一个普通的顶层窗口 |
| `win.open_modal(..)` | 模态打开期间，其所属窗口变为不可操作 |
| `app.open_app_modal(..)` | 只有该模态自身所在的窗口树保持可操作 |

::: danger 设计准则
模态必须自带能关闭它的工具。如果父窗口的工具都消失了，而模态又不提供任何工具，Agent 就被卡死了。
:::

## 乐观并发

每个窗口都带有一个 `version`。工具调用可以携带 `expectedVersion`；一旦不再匹配，Purview 会**在你的处理器运行之前**用 `stale_state`（连同当前版本号）拒绝该调用。两个 Agent 不可能悄无声息地互相覆盖，而这一切你不用写任何代码。

## 其他

**openedWindowIds。** 处理器执行期间打开的窗口会被记录下来，并在该次调用的结果中报告，因此 Agent 能立刻知道它们的 id。

**通知。** 版本号递增会触发 resource-updated 通知，经过合并后广播给所有会话。

**脱敏。** 被标记为敏感的字段永远不会出现在 `app://windows` 中。

**动态 tools/list。** 只有当前可操作的窗口才会贡献工具，且每次变化都会重新计算。
