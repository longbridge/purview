# 使用 purview-gpui

核心 crate 不链接任何工具包，所以把它接到 gpui 上，就意味着每个应用都要重写同一段胶水代码。`purview-gpui` 就是这段代码，只写一次。

## 它解决的问题

gpui 的 `App` 和 `AsyncApp` 都是 `!Send` 的：只能在主线程上访问。而 MCP 服务端跑在后台线程上。于是，一个想拿到 `&mut App` 的处理器就需要一条从后台线程回到主线程的 `Send` 通路——而 gpui 并没有提供公开、且不依赖 channel 的方式把闭包投递过去。

手写的话，这里有五个零件：

1. **一个类型化的 `Send` channel**，传递 `Box<dyn FnOnce(&mut App) + Send>`。
2. **一个投递闭包**，交给 `GuiBridge::builder`，把发送端移到 MCP 线程上。
3. **构建并启动** bridge 及其后台服务端。
4. **主线程上的一个排空循环**，用 `cx.update` 逐个执行投递过来的闭包。
5. **让 `RunningBridge` 活过初始化阶段**——也就是[对外提供服务](./serving)一节里提到的那个陷阱。

::: tip 用上这个 crate 之后
只需一条语句。channel 依然存在——它是必需的 `Send` 桥梁——但你再也不会看到它。
:::

## 安装

```toml
[dependencies]
purview-gpui = "0.1"
gpui = "0.2.2"          # must be the same gpui your UI crates use
schemars = "1"          # only if you use .params()/.returns()
serde = { version = "1", features = ["derive"] }
```

::: warning 版本对齐
依赖图中 `gpui` 必须解析为**唯一**一份——项目里所有 crate 都得就版本达成一致，否则 `App` 类型无法统一，报错信息也会晦涩难懂。可以用 `cargo tree -i gpui` 检查。
:::

## 一次调用完成初始化

在 `Application::run` 内部调用 `Bridge`，此时正好拿得到活跃的 `App`。它返回一个 `PvApp`，窗口从它开出来。

```rust
use gpui::*;
use purview_gpui::Bridge;

fn main() {
    Application::new().run(|cx: &mut App| {
        let papp = Bridge::new()
            .instructions_append("A counter. Use increment/decrement.")
            .http()
            .bind("127.0.0.1:8931")
            .expect("bind the MCP port")
            .install(cx);

        // `papp` is a PvApp; a window's content is described, not assembled.
        let win = papp.open("Counter");
    });
}
```

| `Bridge` 上的方法 | 作用 |
| --- | --- |
| `Bridge::new()` | 创建构建器 |
| `.instructions_append(s)` | 与核心构建器的同名方法一致 |
| `.install_stdio(cx)` | 在后台线程上提供 stdio 服务 |
| `.http()` | 切换到 `HttpBridge`——HTTP 专属的一切都在那边 |

| `HttpBridge` 上的方法 | 作用 |
| --- | --- |
| `.token(token)` | 要求请求携带 `Authorization: Bearer <token>`——参见[授权](./serving#授权) |
| `.bind(addr)` | 构建并绑定，返回 `io::Result<BoundBridge>`。整个初始化过程中唯一会失败的一步——而它能失败的也只有绑定套接字这一件事 |

| `BoundBridge` 上的方法 | 作用 |
| --- | --- |
| `.local_addr()` | 已绑定的地址——是 `SocketAddr` 而非 `Option`。传入端口 `0` 时，这就是你得知操作系统挑了哪个端口的途径 |
| `.install(cx)` | 在后台线程上提供服务并返回 `PvApp`。不可能失败 |
| `.app()` | 服务器**启动之前**的 `PvApp`，用于想先声明窗口的场合 |

::: tip 为什么要分两步
`bind` 单独一步，是为了让 `local_addr()` 在任何东西开始服务之前就已经存在——这正是端口 `0` 可用的前提。它同时把唯一的失败点收拢到一处，所以 `install` 既不返回 `Result`，也不需要一个 panic 版的孪生方法。

同样的道理把 `token` 放在 `HttpBridge` 而不是 `Bridge` 上：它在 stdio 上毫无意义，因为根本没有头可以承载它。核心 crate 在 `GuiBridge::http()` 处做了完全一致的切分。
:::

通过 `.app()` 先声明窗口、随后再 install，意味着任何客户端能读到投影时它都已经是完整的。`install` 返回的是同一个句柄，所以除非你要这个先后顺序，`.app()` 可以不用。

## 它替你接好了什么

`Send` channel、投递闭包、`build()`、后台服务端，以及主线程上的排空循环。`RunningBridge` 被存放在一个 gpui **global** 里，因此它的生命周期恰好等于 `App` 的：应用销毁时服务端优雅停止，而你手上根本没有会被误丢弃的句柄。

::: tip 每个 App 只 install 一次
第二次 install 会替换掉第一次并停掉它的服务端，让第一座桥的窗口再没有任何东西为它投影，而它们的句柄看上去还活着。所以它在任何构建下都直接 panic。
:::

## 描述一个窗口

`Project` 之于 Agent，就是 `Render` 之于人：一个从视图状态到「对面看到什么」的纯函数。`attach` 会在那个本来就要重绘窗口的信号上运行它。

```rust
impl Project for Todos {
    fn project(&self, _cx: &App) -> Projection {
        Projection::new()
            .summary(format!("{} open", self.open()))
            .block(Block::table(["#", "Task", "State"], self.rows()))
            .enable("clear_done", self.items.iter().any(|t| t.done))
    }
}

cx.open_window(options, move |window, cx| {
    let todos = cx.new(|cx| Todos::new(window, cx));
    register_actions(&win, &todos);          // 先注册动作——见下
    win.attach(&todos, window, cx);
    cx.new(|cx| Root::new(todos, window, cx))
})
```

`attach` 把投影窗口和真实窗口缝在一起。它做四件事，因为这四件本来就是一件：

| 它做什么 | 为了什么 |
| --- | --- |
| 让真实窗口用投影的标题 | 标题只说一次，而不是分两处给出、然后各自漂移 |
| 现在描述一次投影，之后每次 `cx.notify()` 再描述一次 | 人看到的那一帧和 Agent 读到的那一版，是同一时刻产生的同一份描述 |
| 真实窗口关闭时退役投影 | Agent 不再被提供一个没人能看见的窗口的工具 |
| 记下这对配对关系 | Agent 驱动的处理器可以拿到真实的 `&mut Window`——见 [`in_window`](#够得着真实窗口) |

::: tip 先注册动作，再 attach
`attach` 会描述第一份投影，所以 `.enable("name", …)` 若指向一个尚未注册的动作，就和任何未知名字一样是空操作。
:::

它没有返回值。gpui 的 observe 类 API 会交回一个 `Subscription`，是因为 gpui 无法知道该由谁持有；而这里知道——它属于这个窗口。把它交给调用方，只会换来一道只有一个正确答案的选择题，外加一个陷阱：丢弃 `Subscription` 就是退订。对同一个窗口 attach 两次，第二次会替换第一次。

::: warning 它替代了什么
没有 `Project` 时，视图要为每个投影块持一个句柄，还要记得调用一个 `sync` 方法。那一层为什么仍然存在、什么时候才该用它，见[窗口与内容块](./windows#让投影跟上状态的两条路)。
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

// No parameters. The error type is fixed, so `Ok(..)` needs no turbofish:
win.actions().add("increment", "Increment").on(on_entity(&counter, |c, cx| {
    c.bump(1, cx);
    Ok(Outcome::message(format!("count = {}", c.count)))
}));

// With parameters — pair it with .params::<T>() so the schema matches:
win.actions().add("add", "Add a todo")
    .params::<Add>()
    .on(on_entity_with(&todos, |p: Add, this, cx| {
        this.items.push(Todo::new(p.text));
        cx.notify();                       // the projection follows from here
        Ok(Outcome::message("added"))
    }));
```

::: tip 什么时候不该用它
`on_entity` 只针对单个 entity。如果一个处理器要操作多个 entity，或者需要先读取某个 global，就该用普通的 `on_ui(|cx: &mut App| …)`——它永远可用。
:::

## 够得着真实窗口

Agent 驱动的动作到达时只有一个裸的 `&mut App`，没有窗口，所以凡是要碰真实控件的事——写入 `InputState`、弹出对话框、推送通知——都得从别处拿到一个。`attach` 已经记下哪个真实窗口在显示哪个视图，`in_window` 就是这次查表加上那次 update：

```rust
win.actions().add("fill", "Fill fields").params::<Fill>()
    .on(on_entity_with(&form, |p: Fill, this, cx| {
        let me = cx.entity();
        in_window(&me, cx, |window, cx| this.write(p, window, cx))?;
        Ok(Outcome::message("updated"))
    }));
```

它以 **entity** 为键，而不是以动作所属的窗口为键——这正是那个别扭的场景需要的：确认模态框的 `confirm` 工具作用在它背后的表单上，要的是表单的窗口，而模态框本身根本没有真实窗口。

::: warning 在哪里调用
在你没有窗口的地方调用它。点击本来就持有一个，而 gpui 不会重入一个已经借出的窗口；从点击路径来，就把你拿到的 `&mut Window` 传下去。如果这个视图从未 attach 过，或它的窗口已经消失，你会得到 `window_not_found`。
:::

## 类型别名

Purview 的每个句柄都对 `Cx` 泛型。在 gpui 里 `Cx` 恒为 `App`，所以该 crate 把它固定下来——这同时也解决了 `purview::Window` 与 `gpui::Window` 的命名冲突：

| 名字 | 是什么 |
| --- | --- |
| `PvApp` | `AppHandle<App>` 的 newtype |
| `PvWindow` | `Window<App>` 的 newtype——与 `gpui::Window` 不冲突 |
| `PvActions<'a>`、`PvAction` | `Actions<'a, App>` 与 `ActionHandle<App>` 的别名 |
| `PvUi` | `Ui<App>`——`async` 处理器用来切回主线程的那个句柄 |

`PvApp` 与 `PvWindow` 是包装而不是别名，这是有意的。核心 crate 带着两条让窗口保持最新的路，而 gpui 只想要其中一条（见[窗口与内容块](./windows#让投影跟上状态的两条路)）；别名做不到这一点，因为 `Window::blocks` 是固有方法，无论怎样小心地藏起句柄类型，它都仍然可调。真要用命令式那一层时，`into_core()` 就在那里——一步，而且必须是有意的。

该 crate 同时再导出 Purview 的非泛型类型（`Projection`、`Block`、`Field`、`Severity`、`ActionError`、`Outcome`、`NoArgs`、`on_ui`），它们都不与 gpui 冲突。`purview_gpui::prelude::*` 就是上面这些，一行搞定：

```rust
use gpui::*;
use purview_gpui::prelude::*;
```

## `cx.purview()`

`PurviewAppExt` 可以把已安装的句柄从 global 里取回来。由于 `Context<V>` 会 deref 到 `App`，它在任何视图或处理器内部都能用——于是一个窗口可以打开另一个窗口，而不必让谁把句柄一路穿过各层构造函数：

```rust
use purview_gpui::PurviewAppExt;

// Inside a cx.listener, or any handler with &mut App:
let detail = cx.purview().open("Detail");
detail.set_projection(Projection::new().summary("Opened on demand"));

// Non-panicking variant when a bridge may not be installed:
if let Some(app) = cx.try_purview() { /* … */ }

// The served address, from anywhere. `None` for stdio, or if no bridge was
// installed.
if let Some(addr) = cx.purview_addr() {
    // Render it, or put "copy the connect command" behind a button.
}
```

`purview_addr` 返回 `Option`，是因为从这里看传输方式确实是未知的——而在初始化现场你已经知道了，所以那边该用不带 `Option` 的 `BoundBridge::local_addr()`。

拿到这个地址之后该怎么办，参见[客户端从哪里连进来](./serving#客户端从哪里连进来)。
