# 視窗與內容區塊

`app.open(title)` 會回傳一個 `Window`。這個視窗給 Agent 看的東西，就是它的**投影**：一段摘要、一串內容區塊，以及它已註冊的動作此刻哪些可用。

## 內容區塊類型

| 建構子 | 適用於 |
| --- | --- |
| `Block::fields([(label, value), …])` | 帶標籤的鍵／值狀態——表單、詳情面板 |
| `Block::table(columns, rows)` | 結構一致的記錄 |
| `Block::list(items)` / `ordered_list` | 序列 |
| `Block::text(s)` | 敘述文字、摘要 |
| `Block::notice(severity, text)` | 驗證與狀態訊息 |
| `Block::media(mime, url)` | 圖片、圖表、螢幕擷圖——用 `.with_alt(s)` 給出文字替代 |
| `Block::custom(payload)` | 任何實作 `Serialize` 且不屬於其他種類的內容 |

## 讓投影跟上狀態的兩條路

投影必須跟著它所鏡射的狀態走，而該走哪一條只取決於一件事：**你的宿主會不會告訴你狀態變了？**

| 你的宿主 | 用哪一條 |
| --- | --- |
| 會發出變更訊號——gpui 的 `cx.notify()`，或任何你掛得上的觀察者 | **描述**整個視窗：從狀態建出一個 `Projection` 交出去 |
| 不會——headless 橋接、沒有變更事件的工具套件 | **修補**視窗：每個區塊持一個控制柄，透過它寫入 |

### 描述

```rust
win.set_projection(
    Projection::new()
        .summary("12 unread")
        .block(Block::fields([("Unread", 12), ("Total", 340)]))
        .block(Block::notice(Severity::Info, "Syncing…")),
);
```

`Projection` 就是完整的描述，所以沒有「部分寫入」需要你去推敲：沒提到的摘要就是沒有摘要，區塊就正好是列出的這些。它會作為**一次寫入**落地——一把鎖、一次版本遞增、一則通知——所以 Agent 不可能只讀到其中一半。又因為底層每次寫入都會比較，描述一個沒有變化的視窗完全不耗成本，這才讓「每次重繪都描述一遍」是安全的。

內容區塊按**位置**比對：同一位置、同一種類的區塊，內容變化時會保留它的 `block.id`。每次都描述同一串區塊，id 對引用過它的 Agent 就是穩定的；而有條件地略去某個區塊，它下次出現時會拿到新的 id，因為 id 永不重用。這正是「沒有問題時也發一則 `Severity::Success` 的 notice」的好理由。

只有動作可用性是開關，而不是整體替換：

```rust
Projection::new()
    .block(Block::table(["#", "Task"], rows))
    .enable("clear_done", any_done)   // 未提及的動作維持註冊時的值
```

內容區塊是匿名的、按位置認，所以一個值就能把它們說完；動作不是——它帶著 schema 與處理器，任何投影都無法重新宣告。所以**「有哪些動作」在註冊時決定，「此刻提供哪些」由投影決定。**

::: tip 在 gpui 上不要自己呼叫它
實作 `Project`，讓 `attach` 在那個本來就會重繪視窗的 notify 上替你呼叫——見[描述一個視窗](./gpui-setup#描述一個視窗)。
:::

### 修補

另一層，給那些沒有變更訊號可掛的宿主。`win.blocks()` 會附加一個內容區塊，並回傳一個具型別的控制柄供你日後寫入：

```rust
let win = app.open("Inbox");
win.set_summary("12 unread");

let stats  = win.blocks().fields([("Unread", 12), ("Total", 340)]);
let banner = win.blocks().notice(Severity::Info, "Syncing…");

// 之後，在你的狀態發生變化的地方：
stats.set("Unread", 11);
banner.set(Severity::Success, "Up to date");
```

控制柄的每個方法都是一次投影更新：版本號遞增與客戶端通知都是自動完成的。

只要狀態不只是單一純量，就寫**一個**方法把當前狀態整體鏡射過去，並在每次變更之後呼叫它：

```rust
impl Todos {
    /// 投影唯一被寫入的地方。
    fn sync(&self) {
        self.table.set_rows(self.items.iter().enumerate().map(|(i, t)| {
            [
                (i + 1).to_string(),
                t.text.clone(),
                if t.done { "done" } else { "open" }.to_string(),
            ]
        }));
    }

    /// 先改，再同步——按鈕與 Agent 動作共用的那一條路徑。
    fn mutate(&mut self, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
    }
}
```

`set_rows`（以及 `ListHandle::set_all`）一步替換整個集合，而且它是寫入集合的**唯一**方式：逐格寫入的 API 會每格取一次鎖、每格遞增一次 `version`，還會讓 Agent 在同步途中讀到一個半成品的區塊。`set_projection` 就是同一個論證放大到整個視窗——這也正是為什麼上面這套紀律只在「沒有人能替你呼叫」的地方才需要。

::: warning 在 gpui 上夠不著
`PvWindow` 刻意不暴露 `blocks()`，所以這一節在 gpui 上根本編譯不過——在那裡，視窗是被描述的。如果你確實有理由伸到這一層，`into_core()` 就是那道門；為什麼是一道門而不是一片敞地，見[型別別名](./gpui-setup#型別別名)。
:::

::: warning 欄位是 upsert
`FieldsHandle::set` 在標籤未知時會附加一個欄位，而不是回報錯誤。這讓投影可以動態增長欄位——但也意味著標籤打錯只會靜靜多出一個欄位，而不是失敗。
:::

## 大型集合

不要把成千上萬列都投影出去。只鏡射一頁，並且說清楚，用 `table_truncated` / `list_truncated`，讓 Agent 知道它看到的是一個切片：

```rust
// 描述：這一頁與它在整體中的位置，一起重新說明。
Projection::new().block(Block::table_truncated(
    ["Seq", "Kind"],
    events[start..end].iter().map(row),
    start as u64,
    events.len() as u64,
))
```

::: warning 修補一個截斷區塊
`set_rows` **不會**調整 `total`。在截斷區塊上，真實數量每次變化時都要用 `set_truncation` 重新說明——兩次呼叫，而漏掉第二次會讓 Agent 對「自己沒看到多少」產生錯誤印象。描述整個視窗沒有這個陷阱：offset 與 total 跟列資料本來就在同一份描述裡。
:::

## 敏感值

被遮蔽的欄位會被鏡射，但絕不會以明文離開（§4.5）。

```rust
// 描述：遮蔽就是這個欄位本身的一部分。
Block::fields([
    Field::new("Recipient", "Alice"),
    Field::sensitive("Password"),                 // 顯示為 ••••••
    Field::masked("Account", "••5678"),           // 自訂的遮蔽顯示
])

// 修補：把標籤標記一次，之後就像寫普通欄位一樣寫它。
let f = win.blocks().fields([("Account", "")]);
f.set_sensitive("Account", true);
f.set("Account", "12345678");   // 會被鏡射，但絕不出現在 app://windows 裡
```

::: warning 兩種不同的保證
`set_sensitive` 之後會拒絕存入明文，所以即使你寫得草率，這個標記仍然護住那個欄位。而描述沒有標記替你擋著：你放進 `Field` 的東西就是 Agent 看到的東西，所以要在建構時就遮蔽——傳進去的必須是遮蔽後的顯示值，絕不是真值。
:::
