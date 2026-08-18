# 免費獲得的協定行為

以下這些全都是由投影推導出來的。它們沒有任何程式碼要你寫——而這正是它們容易被忘記的原因。

## 可操作性與模態鏈

開啟模態會改變 Agent 可以操作哪些視窗。purview 會重新計算 `operableWindowIds`，並**把被阻擋視窗的工具從 `tools/list` 中移除**：這是表達「某個視窗目前不可用」最清楚的訊號。

```rust
let confirm = win.open_modal("Confirm");   // window-modal: blocks its owner
let alert   = app.open_app_modal("Alert"); // app-modal: collapses to its own tree
confirm.close();                           // operability is restored
```

| 開啟方式 | 對可操作集合的影響 |
| --- | --- |
| `app.open(..)` | 一個普通的頂層視窗 |
| `win.open_modal(..)` | 模態開啟期間，其擁有者變為不可操作 |
| `app.open_app_modal(..)` | 只有模態自身的樹狀結構仍可操作 |

::: danger 設計準則
模態必須帶有能關閉自己所需的工具。如果父視窗的工具消失了，而模態又沒提供任何工具，Agent 就會卡死。
:::

## 樂觀並行

每個視窗都帶有一個 `version`。工具呼叫可以附上 `expectedVersion`；一旦它已不再相符，purview 就會**在你的處理器執行之前**以 `stale_state`（附帶當前版本）拒絕該次呼叫。兩個 Agent 不可能默默互相覆寫，而你什麼都不必寫就能得到這項保障。

## 其餘部分

**openedWindowIds。** 在處理器執行期間開啟的視窗會被追蹤，並在該次呼叫的結果中回報，讓 Agent 立刻得知它們的 id。

**通知。** 版本遞增會觸發資源更新通知，經合併後廣播給每一個 session。

**遮蔽。** 標記為敏感的欄位絕不會出現在 `app://windows` 中。

**動態 tools/list。** 只有當下可操作的視窗才會貢獻工具，並在每次變更時重新計算。
