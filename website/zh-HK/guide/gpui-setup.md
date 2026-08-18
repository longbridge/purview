# 設定與處理器

## 一次呼叫完成設定

在 `Application::run` 內部呼叫 `Bridge`，此時手上正握著存活的 `App`。它會回傳一個 `purview::AppHandle<App>`——從這裡開始你就回到核心 API 了。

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
| `Bridge::new()` | 開始建構 |
| `.instructions_append(s)` | 與核心建構器的同名方法相同 |
| `.install_http(cx, addr)` | 在背景執行緒上提供 Streamable HTTP 服務 |
| `.install_stdio(cx)` | 在背景執行緒上提供 stdio 服務 |

### 它替你接好了什麼

那條 `Send` channel、投遞閉包、`build()`、背景伺服器，以及主執行緒上的排空迴圈。`RunningBridge` 被收進一個 gpui **global**，因此它的生命週期正好就是 `App` 的生命週期：應用程式收尾時伺服器會優雅停止，而且根本沒有控制柄可以讓你誤手釋放。

::: tip 每個 App 只安裝一次
第二次安裝會取代第一次，並停掉它的伺服器；開發階段有 `debug_assert` 會抓到這種情況。
:::

## Entity 處理器

自己手寫時，每個驅動視圖的動作都在重複同樣兩個動作——複製 entity，然後 `entity.update(app, …)`：

```rust
// Without the helper:
let c = counter.clone();
win.actions().add("increment", "Increment").on(on_ui(move |app: &mut App| {
    let n = c.update(app, |c, cx| { c.bump(1, cx); c.count });
    Ok::<_, ActionError>(Outcome::message(format!("count = {n}")))
}));
```

`on_entity` 把這一切收攏起來。閉包會收到 `&mut V` 和 `&mut Context<V>`——與 `cx.listener` 拿到的是同一組，所以 Agent 動作和按鈕點擊的寫法完全一致：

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

::: tip 什麼時候不要用它
`on_entity` 只針對單一個 entity。若處理器會觸及多個 entity，或需要先讀取某個 global，就該改用普通的 `on_ui(|cx: &mut App| …)`——它永遠都可用。
:::

## 型別別名

Purview 的每個控制柄都對 `Cx` 泛型化。對 gpui 而言它永遠是 `App`，所以這個 crate 提供了一組別名——同時也解決了 `purview::Window` 與 `gpui::Window` 的名稱衝突：

| 別名 | 等於 |
| --- | --- |
| `PvApp` | `AppHandle<App>` |
| `PvWindow` | `Window<App>`——與 `gpui::Window` 不衝突 |
| `PvFields`、`PvTable`、`PvList`、`PvText`、`PvNotice`、`PvMedia`、`PvBlock` | 各種內容區塊控制柄 |
| `PvAction`、`PvBlockRef`、`PvBlocks<'a>`、`PvActions<'a>` | 其餘型別 |
| `PvUi` | `Ui<App>`——`async` 處理器擷取它以便跳回主執行緒 |

這個 crate 也會重新匯出 Purview 的非泛型型別（`ActionError`、`Outcome`、`Severity`、`Block`、`Field`、`NoArgs`、`on_ui`），它們都不會與 gpui 衝突——所以 `use purview_gpui::*;` 與 `use gpui::*;` 並存是安全的。

## `cx.purview()`

`PurviewAppExt` 會把已安裝的控制柄從 global 裡讀回來。由於 `Context<V>` 可 deref 成 `App`，它在任何視圖或處理器裡都能用——因此一個視窗可以開啟另一個視窗，而不必有人把 `AppHandle` 一路穿過建構函式傳下去：

```rust
use purview_gpui::PurviewAppExt;

// Inside a cx.listener, or any handler with &mut App:
let detail = cx.purview().open("Detail");
detail.set_summary("Opened on demand");

// Non-panicking variant when a bridge may not be installed:
if let Some(app) = cx.try_purview() { /* … */ }
```
