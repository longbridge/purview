---
layout: home
hero:
  name: Purview
  text: 讓 AI Agent 讀懂並操作你的 GUI
  tagline: 透過 MCP 把多視窗桌面應用程式暴露給 AI Agent——讀取所有視窗，操作目前可操作的視窗；使用者照常點按鈕，兩邊始終基於同一份投影保持同步。
  actions:
    - theme: brand
      text: 開始使用
      link: /zh-HK/guide/
    - theme: alt
      text: 協定規範
      link: /zh-HK/spec/
    - theme: alt
      text: GitHub
      link: https://github.com/longbridge/purview
features:
  - title: 語義化，而非像素
    details: Agent 讀到的是帶標籤的欄位和結構化的列，而不是需要費力辨認的螢幕擷圖。無需視覺模型，也不必猜測座標。
  - title: 協定細節由函式庫承擔
    details: 動態 tools/list、模態鏈收縮可操作集合、樂觀並行、敏感資訊遮蔽、合併後的變更通知——全部由你維護的那份投影推導得出。
  - title: 一份投影，兩個驅動方
    details: 使用者的輸入和 Agent 的動作走同一條程式碼路徑，因此不可能出現分歧。
  - title: 核心不綁定 GUI 框架
    details: Purview 本身不連結任何 GUI 函式庫。它只需你註冊一個閉包來抵達主執行緒——gpui、Slint、GTK、egui 皆可。
---
