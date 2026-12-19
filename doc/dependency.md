## gpui-component 依赖树（Mermaid）

> 依赖方向：A → B 表示 A 依赖 B；实线＝强依赖，虚线＝feature 开关的可选依赖。

```mermaid
graph TD
    APP["你的应用<br/>如 firepush-pc"]

    subgraph FAC["门面 / 上层"]
        KIT["gpui-kit<br/>一体化门面 · component feature"]
        WEBVIEW["gpui-webview<br/>基于 wry 的 WebView"]
    end

    COMP["gpui-component<br/>组件库 60+ 组件 ⭐ 核心"]

    subgraph FOUND["内部基础层"]
        BASE["gpui-base<br/>行为 / 交互 / 基础设施"]
        MACROS["gpui-component-macros<br/>过程宏"]
        ASSETS["gpui-kit-assets<br/>默认图标 / 主题资源"]
    end

    subgraph GPUI["GPUI 底座（后端可切换）"]
        GPUI0["gpui = 0.3.0<br/>官方 crates.io · 默认 gpui-pre"]
        GPUIFAST["gpui-fast<br/>可选替代后端"]
        PMACROS["gpui_macros<br/>宏（随后端走）"]
    end

    THIRD["第三方：serde / ropey / markdown /<br/>lsp-types / sum-tree / tracing / smol ..."]

    APP --> KIT
    APP -.->|也可直接用| COMP
    WEBVIEW --> KIT
    KIT -->|component feature| COMP

    COMP --> BASE
    COMP --> MACROS
    COMP --> ASSETS
    COMP --> THIRD
    COMP -.->|默认 gpui-pre feature| GPUI0
    COMP -.->|gpui-fast feature| GPUIFAST
    COMP --> PMACROS

    BASE -.->|gpui-pre| GPUI0
    BASE -.->|gpui-fast| GPUIFAST

    classDef target fill:#fff1f0,stroke:#d4380d,stroke-width:2px;
    classDef found fill:#e6f4ff,stroke:#1677ff,stroke-width:1px;
    classDef gpui fill:#f6ffed,stroke:#52c41a,stroke-width:1px;
    class COMP target;
    class BASE,MACROS,ASSETS found;
    class GPUI0,GPUIFAST,PMACROS gpui;
```

要点：
- `gpui-component` **单向依赖** `gpui`（自身可选依赖 + 经 `gpui-base` 传递），并非互不依赖。
- 当前 `main`：官方 crates.io `gpui = "=0.3.0"`，可切 `gpui-fast` 后端；旧版为 `gpui-pre` snapshot，以项目实际锁定版本为准。
- ⚠️ firepush 用的是 zed fork 的 gpui，与官方 `=0.3.0` 不同源，直接引入会出现两套 gpui 的类型冲突；需用 `[patch]` 统一到同一来源/rev。