# 初始化与处理器

## 一次调用完成初始化

在 `Application::run` 内部调用 `Bridge`，此时正好拿得到活跃的 `App`。它返回一个 `purview::AppHandle<App>`——从这里开始，你就回到了核心 API。

```rust
use gpui::*;
use purview_gpui::Bridge;

fn main() {
    Application::new().run(|cx: &mut App| {
        let papp = Bridge::new()
            .instructions_append("A counter. Use increment/decrement.")
            .install_http(cx, "127.0.0.1:8931");

        // `papp` is a purview::AppHandle<App> — describe windows as usual.
        let win = papp.open("Counter");
        win.set_summary("A counter you can drive from the UI or an agent");
    });
}
```

| 方法 | 作用 |
| --- | --- |
| `Bridge::new()` | 创建构建器 |
| `.instructions_append(s)` | 与核心构建器的同名方法一致 |
| `.install_http(cx, addr)` | 在后台线程上提供 Streamable HTTP 服务 |
| `.install_stdio(cx)` | 在后台线程上提供 stdio 服务 |

### 它替你接好了什么

`Send` channel、投递闭包、`build()`、后台服务端，以及主线程上的排空循环。`RunningBridge` 被存放在一个 gpui **global** 里，因此它的生命周期恰好等于 `App` 的：应用销毁时服务端优雅停止，而你手上根本没有会被误丢弃的句柄。

::: tip 每个 App 只 install 一次
第二次 install 会替换掉第一次并停掉它的服务端；开发期有 `debug_assert` 会捕获这种情况。
:::

## Entity 处理器

手写时，每个驱动视图的动作都在重复同样两步——克隆 entity，然后 `entity.update(app, …)`：

```rust
// Without the helper:
let c = counter.clone();
win.actions().add("increment", "Increment").on(on_ui(move |app: &mut App| {
    let n = c.update(app, |c, cx| { c.bump(1, cx); c.count });
    Ok::<_, ActionError>(Outcome::message(format!("count = {n}")))
}));
```

`on_entity` 把这两步收了起来。闭包接收 `&mut V` 和 `&mut Context<V>`——正是 `cx.listener` 拿到的那一对，于是 Agent 动作和按钮点击的写法完全一致：

```rust
use purview_gpui::{on_entity, on_entity_with};

// No parameters:
win.actions().add("increment", "Increment").on(on_entity(&counter, |c, cx| {
    c.bump(1, cx);
    Ok::<_, ActionError>(Outcome::message(format!("count = {}", c.count)))
}));

// With parameters — pair it with .params::<T>() so the schema matches:
win.actions().add("add", "Add a todo")
    .params::<Add>()
    .on(on_entity_with(&todos, |p: Add, this, cx| {
        this.mutate(cx, |s| s.items.push(Todo::new(p.text)));
        Ok::<_, ActionError>(Outcome::message("added"))
    }));
```

::: tip 什么时候不该用它
`on_entity` 只针对单个 entity。如果一个处理器要操作多个 entity，或者需要先读取某个 global，就该用普通的 `on_ui(|cx: &mut App| …)`——它永远可用。
:::

## 类型别名

Purview 的每个句柄都对 `Cx` 泛型。在 gpui 里 `Cx` 恒为 `App`，因此该 crate 提供了一组别名——这同时也解决了 `purview::Window` 与 `gpui::Window` 的命名冲突：

| 别名 | 等价于 |
| --- | --- |
| `PvApp` | `AppHandle<App>` |
| `PvWindow` | `Window<App>`——与 `gpui::Window` 不冲突 |
| `PvFields`、`PvTable`、`PvList`、`PvText`、`PvNotice`、`PvMedia`、`PvBlock` | 各类内容块句柄 |
| `PvAction`、`PvBlockRef`、`PvBlocks<'a>`、`PvActions<'a>` | 其余类型 |
| `PvUi` | `Ui<App>`——`async` 处理器用来切回主线程的那个句柄 |

该 crate 还重新导出了 Purview 的非泛型类型（`ActionError`、`Outcome`、`Severity`、`Block`、`Field`、`NoArgs`、`on_ui`），它们都不与 gpui 冲突——所以 `use purview_gpui::*;` 可以和 `use gpui::*;` 放在一起，不会有问题。

## `cx.purview()`

`PurviewAppExt` 可以把已安装的句柄从 global 里取回来。由于 `Context<V>` 会 deref 到 `App`，它在任何视图或处理器内部都能用——于是一个窗口可以打开另一个窗口，而不必让谁把 `AppHandle` 一路穿过各层构造函数：

```rust
use purview_gpui::PurviewAppExt;

// Inside a cx.listener, or any handler with &mut App:
let detail = cx.purview().open("Detail");
detail.set_summary("Opened on demand");

// Non-panicking variant when a bridge may not be installed:
if let Some(app) = cx.try_purview() { /* … */ }
```
