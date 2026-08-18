# 为什么需要 purview-gpui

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
依赖图中 `gpui` 必须解析为**唯一**一份。如果你同时用了 `gpui-component`，请让它停留在锁定同一版本 gpui 的发布上，否则 `App` 类型无法统一，报错信息也会晦涩难懂。可以用 `cargo tree -i gpui` 检查。
:::
