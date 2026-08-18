---
layout: home
hero:
  name: Purview
  text: 让 AI Agent 读懂并操作你的 GUI
  tagline: 通过 MCP 把多窗口桌面应用暴露给 AI Agent——读取所有窗口，操作当前可操作的窗口；用户照常点按钮，两边始终基于同一份投影保持同步。
  actions:
    - theme: brand
      text: 开始使用
      link: /zh-CN/guide/
    - theme: alt
      text: 协议规范
      link: /zh-CN/spec/
    - theme: alt
      text: GitHub
      link: https://github.com/longbridge/purview
features:
  - title: 语义化，而非像素
    details: Agent 读到的是带标签的字段和结构化的行，而不是需要费力辨认的截图。无需视觉模型，也不必猜测坐标。
  - title: 协议细节由库承担
    details: 动态 tools/list、模态链收缩可操作集合、乐观并发、敏感信息脱敏、合并后的变更通知——全部由你维护的那份投影推导得出。
  - title: 一份投影，两个驱动方
    details: 人的输入和 Agent 的动作走同一条代码路径，因此不可能出现分歧。
  - title: 核心不绑定 GUI 框架
    details: Purview 本身不链接任何 GUI 库。它只需你注册一个闭包来抵达主线程——gpui、Slint、GTK、egui 皆可。
---
