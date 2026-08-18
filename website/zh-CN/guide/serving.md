# 对外提供服务

一共两类做法，取决于运行时（runtime）是否由*你*掌管。

## 你已经跑在 tokio 上

```rust
bridge.serve_stdio().await?;                    // one client over stdio
bridge.serve_http("127.0.0.1:8931").await?;     // many clients, Streamable HTTP
```

两者都会消费掉 bridge，并一直运行到连接关闭。此外还有 `serve`，可用于任意 rmcp 传输（一对双向的 `AsyncRead`/`AsyncWrite`）。

## 你有一个 GUI 事件循环

你的应用占据主线程，自身又没有运行时，因此服务端要放到一个自带运行时的后台线程上：

```rust
let running = bridge.spawn_http("127.0.0.1:8931"); // or spawn_stdio()
// run your GUI event loop here…
// keep `running` alive: dropping it stops the server.
```

::: danger 唯一的生命周期陷阱
`RunningBridge::drop` 会优雅地关停服务端。如果你让这个句柄在初始化结束时就离开作用域，服务端会立刻停止——而你的应用还在照常运行，只是悄无声息地再也连不上了。`RunningBridge::stop()` 是它的显式版本。

`purview-gpui` 彻底消除了这个陷阱：它把该句柄的生命周期绑定到 gpui `App` 上。参见[初始化与处理器](./gpui-setup)。
:::

## 选择传输方式

| 传输 | 客户端数量 | 适用于 |
| --- | --- | --- |
| stdio | 一个 | Agent 把你的应用作为子进程启动 |
| Streamable HTTP | 多个，共享同一份投影 | 长期运行的桌面应用；多个 Agent 或浏览器客户端 |

默认情况下，HTTP 服务端只接受来自 loopback 的 `Host` 头（防止 DNS 重绑定攻击）。如需在局域网内访问，请通过反向代理暴露，而不要放宽这项限制。
