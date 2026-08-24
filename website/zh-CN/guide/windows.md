# 窗口与内容块

`app.open(title)` 返回一个 `Window`。这个窗口给 Agent 看的东西，就是它的**投影**：一个概述、一串内容块，以及它已注册的动作此刻哪些可用。

## 内容块类型

| 构造器 | 适用于 |
| --- | --- |
| `Block::fields([(label, value), …])` | 带标签的键值状态——表单、详情面板 |
| `Block::table(columns, rows)` | 结构一致的记录 |
| `Block::list(items)` / `ordered_list` | 序列 |
| `Block::text(s)` | 说明文字、概述 |
| `Block::notice(severity, text)` | 校验与状态提示 |
| `Block::media(mime, url)` | 图片、图表、截图——用 `.with_alt(s)` 给出文字替代 |
| `Block::custom(payload)` | 任何实现了 `Serialize` 且不属于其他类型的数据 |

## 让投影跟上状态的两条路

投影必须跟着它所镜像的状态走，而怎么走只取决于一件事：**你的宿主会不会告诉你状态变了？**

| 你的宿主 | 用哪条 |
| --- | --- |
| 会给出变更信号——gpui 的 `cx.notify()`，或任何你能挂上的观察者 | **描述**整个窗口：从状态构造一个 `Projection` 交出去 |
| 不会——headless 桥、没有变更事件的工具包 | **修补**窗口：每个块持一个句柄，通过它写入 |

### 描述

```rust
win.set_projection(
    Projection::new()
        .summary("12 unread")
        .block(Block::fields([("Unread", 12), ("Total", 340)]))
        .block(Block::notice(Severity::Info, "Syncing…")),
);
```

`Projection` 就是完整的描述，所以没有「部分写入」需要你去推理：没提到的概述就是没有概述，块就正好是列出的这些。它作为**一次写入**落地——一把锁、一次版本递增、一条通知——所以 Agent 不可能读到其中的一半。又因为底层每次写入都会比较，描述一个没有变化的窗口完全不花代价，这才使得「每次重绘都描述一遍」是安全的。

内容块按**位置**匹配：同一位置、同一种类的块，内容变化时会保留它的 `block.id`。每次都描述同一串块，id 对引用过它的 Agent 就是稳定的；而有条件地省略某个块，它下次出现时会拿到新 id，因为 id 永不复用。这正是「没有问题时也发一条 `Severity::Success` 的 notice」的好理由。

只有动作可用性是开关，而不是整体替换：

```rust
Projection::new()
    .block(Block::table(["#", "Task"], rows))
    .enable("clear_done", any_done)   // 未提及的动作保持注册时的值
```

内容块是匿名的、按位置认，所以一个值能把它们说完；动作不是——它带着 schema 和处理器，任何投影都无法重新声明。所以**「有哪些动作」在注册时定，「此刻提供哪些」由投影决定。**

::: tip 在 gpui 上不要自己调它
实现 `Project`，让 `attach` 在那个已经会重绘窗口的 notify 上替你调用——见[描述一个窗口](./gpui-setup#描述一个窗口)。
:::

### 修补

另一层，给那些没有变更信号可挂的宿主。`win.blocks()` 追加一个内容块，并返回一个类型化句柄供你日后写入：

```rust
let win = app.open("Inbox");
win.set_summary("12 unread");

let stats  = win.blocks().fields([("Unread", 12), ("Total", 340)]);
let banner = win.blocks().notice(Severity::Info, "Syncing…");

// 之后，在你的状态发生变化的地方：
stats.set("Unread", 11);
banner.set(Severity::Success, "Up to date");
```

句柄的每个方法都是一次投影更新：版本号递增和客户端通知都是自动完成的。

只要不是单个标量那么简单，就写**一个**方法把当前状态整体镜像过去，并在每次变更后调用它：

```rust
impl Todos {
    /// 投影唯一被写入的地方。
    fn sync(&self) {
        self.table.set_rows(self.items.iter().enumerate().map(|(i, t)| {
            [
                (i + 1).to_string(),
                t.text.clone(),
                if t.done { "done" } else { "open" }.to_string(),
            ]
        }));
    }

    /// 先改，再同步——按钮和 Agent 动作共用的那一条路径。
    fn mutate(&mut self, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
    }
}
```

`set_rows`（以及 `ListHandle::set_all`）一步替换整个集合，而且它是写入集合的**唯一**方式：逐格写入的 API 会每格取一次锁、每格递增一次 `version`，还会让 Agent 在同步途中读到一个半成品的块。`set_projection` 就是同一个论证放大到整个窗口——这也正是为什么上面这套纪律只在「没人能替你调用」的地方才需要。

::: warning 在 gpui 上够不着
`PvWindow` 刻意不暴露 `blocks()`，所以这一节在 gpui 上根本编译不过——在那里，窗口是被描述的。如果你确有理由伸到这一层，`into_core()` 就是那道门；为什么是一道门而不是一片敞地，见[类型别名](./gpui-setup#类型别名)。
:::

::: warning 字段是 upsert
`FieldsHandle::set` 在标签未知时会追加一个字段，而不是报错。这让投影可以动态增长字段——但也意味着拼错标签会静默多出一个字段，而不是失败。
:::

## 大集合

不要把上千行都投影出去。只镜像一页，并且说清楚，用 `table_truncated` / `list_truncated`，让 Agent 知道它看到的是一个切片：

```rust
// 描述：这一页和它在整体中的位置，一起重新说明。
Projection::new().block(Block::table_truncated(
    ["Seq", "Kind"],
    events[start..end].iter().map(row),
    start as u64,
    events.len() as u64,
))
```

::: warning 修补一个截断块
`set_rows` **不会**调整 `total`。在截断块上，真实数量每次变化时都要用 `set_truncation` 重新说明——两次调用，而漏掉第二次会让 Agent 对「自己没看到多少」形成错误印象。描述整个窗口没有这个陷阱：offset 和 total 与行数据本来就在同一份描述里。
:::

## 敏感值

被脱敏的字段会被镜像，但绝不会以明文离开（§4.5）。

```rust
// 描述：脱敏就是这个字段本身的一部分。
Block::fields([
    Field::new("Recipient", "Alice"),
    Field::sensitive("Password"),                 // 显示为 ••••••
    Field::masked("Account", "••5678"),           // 自定义的脱敏显示
])

// 修补：把标签标记一次，之后就像写普通字段一样写它。
let f = win.blocks().fields([("Account", "")]);
f.set_sensitive("Account", true);
f.set("Account", "12345678");   // 会被镜像，但绝不出现在 app://windows 里
```

::: warning 两种不同的保证
`set_sensitive` 之后会拒绝存入明文，所以即便你写得粗心，这个标记也仍然保护着该字段。而描述没有标记替你兜着：你放进 `Field` 的东西就是 Agent 看到的东西，所以要在构造时就脱敏——传进去的必须是脱敏后的显示值，绝不是真值。
:::
