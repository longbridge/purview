# 為何需要 purview-gpui

核心 crate 不連結任何工具組，所以要把它接到 gpui 上，就得在每個應用程式裡重複寫同一段黏合程式碼。`purview-gpui` 就是那段程式碼，只寫一次。

## 它解決的問題

gpui 的 `App` 和 `AsyncApp` 都是 `!Send`：它們只能在主執行緒上被觸碰。而 MCP 伺服器跑在背景執行緒上。因此，想取得 `&mut App` 的處理器需要一條從那條執行緒回到主執行緒的 `Send` 路徑——而 gpui 並沒有提供公開、不經 channel 的方式把閉包投遞過去。

自己手寫的話，這件事有五個環節：

1. **一條具型別的 `Send` channel**，傳遞 `Box<dyn FnOnce(&mut App) + Send>`。
2. **一個投遞閉包**，交給 `GuiBridge::builder`，把 sender 移到 MCP 執行緒上。
3. **建立並啟動** bridge 及其背景伺服器。
4. **主執行緒上的排空迴圈**，透過 `cx.update` 逐一套用被投遞過來的閉包。
5. **讓 `RunningBridge` 活過初始化結尾**——也就是[提供服務](./serving)裡提到的那個陷阱。

::: tip 用了這個 crate 之後
一行陳述式就好。channel 依然存在——它是必要的 `Send` 橋樑——但你永遠看不到它。
:::

## 安裝

```toml
[dependencies]
purview-gpui = "0.1"
gpui = "0.2.2"          # must be the same gpui your UI crates use
schemars = "1"          # only if you use .params()/.returns()
serde = { version = "1", features = ["derive"] }
```

::: warning 版本對齊
`gpui` 在相依圖中必須解析成**單一**副本。如果你同時用了 `gpui-component`，請讓它停在鎖定同一個 gpui 的發行版本上，否則 `App` 型別將無法統一，而錯誤訊息會相當難以理解。用 `cargo tree -i gpui` 檢查。
:::
