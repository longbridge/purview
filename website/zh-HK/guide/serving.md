# 提供服務

分成兩大類，取決於*你*是否擁有 runtime。

## 你已經跑在 tokio 上

```rust
bridge.serve_stdio().await?;                    // one client over stdio
bridge.serve_http("127.0.0.1:8931").await?;     // many clients, Streamable HTTP
```

兩者都會消耗掉 bridge，並一直執行直到連線關閉。另外還有 `serve`，可搭配任何 rmcp 傳輸層（一組雙向的 `AsyncRead`／`AsyncWrite`）。

## 你有 GUI 事件迴圈

你的應用程式佔用了主執行緒，而且本身沒有 runtime，因此伺服器會被放到一條擁有自己 runtime 的背景執行緒上：

```rust
let running = bridge.spawn_http("127.0.0.1:8931"); // or spawn_stdio()
// run your GUI event loop here…
// keep `running` alive: dropping it stops the server.
```

::: danger 唯一的生命週期陷阱
`RunningBridge::drop` 會優雅地關閉伺服器。如果你讓這個控制柄在初始化結束時離開作用域，伺服器就會立刻停止——而你的應用程式仍在執行，只是默默地再也無法被連上。`RunningBridge::stop()` 則是明確地做同一件事。

`purview-gpui` 徹底消除了這個陷阱：它把控制柄的生命週期綁定到 gpui `App` 上。參見[設定與處理器](./gpui-setup)。
:::

## 選擇傳輸方式

| 傳輸方式 | 客戶端數 | 適用於 |
| --- | --- | --- |
| stdio | 一個 | Agent 把你的應用程式當成子行程啟動 |
| Streamable HTTP | 多個，共用同一份投影 | 長時間執行的桌面應用程式；多個 Agent 或瀏覽器客戶端 |

預設情況下，HTTP 伺服器只接受 loopback 的 `Host` 標頭（防範 DNS rebinding）。若要在區域網路上開放，請透過反向代理，而不是放寬這項限制。
