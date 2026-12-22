# 外观主题：实时预览 / 保存回滚 与 浅色预览区外围配色分析

> 记录时间：2026-12-22 11:10；方案定稿：2026-12-22 11:40（意图 2）/ 11:51（意图 1 取消语义）
> 基线提交：`456276d`（`style(ui): 浅色主题改为中性灰白，对齐 WorkBuddy 视觉风格`）
> 状态：**仅分析与方案定稿，未改项目代码**；意图 1、意图 2 均已定稿，待一并落地。

---

## 背景

- 设置对话框左侧导航最上方已新增「外观」（`APPEARANCE_TAB = 7`），右侧「样式」下拉框 `THEME_STYLE_OPTIONS = ["深色", "浅色"]`（`src/pcpush_ui/dialogs.rs:1069-1071`）。
- `src/pcpush_ui/theme.rs` 提供全局原子主题 + 与 gpui 同签名的 `rgb()`/`rgba()` 包装，覆盖 5 个 UI 文件约 300 处颜色调用；浅色为中性灰白体系，联动 `gpui_component::theme::Theme::change(Dark/Light)`，持久化到 `prefs.json` 的 `theme` 字段（0=深色默认 / 1=浅色）。
- 当前行为：**点「保存」时才切换主题**并写盘；「取消」仅 `w.remove_window()`，主题不动。

---

## 意图 1：外观样式改为「实时预览 + 保存提交 + 取消回滚」

### 期望行为矩阵

| 动作 | 期望行为 | 是否写 `prefs.json` |
|---|---|---|
| 下拉选中某样式 | **立即**切换全局主题 + 组件库主题 + 刷新所有窗口（主窗口与设置窗口本身），产生实时预览效果 | **否** |
| 点「保存」 | 把当前选中值持久化，关闭窗口 | **是** |
| 点「取消」 | 主题回滚到**打开设置对话框时**的样式（同步全局状态 + 组件库 + 刷新窗口），窗口关闭；其他设置项一律不生效 | **否** |

### 现状代码路径

| 位置 | 当前实现 |
|---|---|
| `dialogs.rs:1118` | `pub theme_sel: Entity<SelectState<Vec<&'static str>>>` |
| `dialogs.rs:1209-1211` | `SettingsWindow::new()` 按 `current_theme()` 初始化下拉选中项 |
| `dialogs.rs:1421-1424` | `save()` 中读取 `theme_sel.selected_value()`，调 `AppTheme::from_label()` → `super::theme::apply_theme(theme, cx)` |
| `dialogs.rs:1661-1665` | `cancel_btn()` 仅 `w.remove_window()` |
| `theme.rs:59-64` | `apply_theme()` = `set_theme()` + `save_theme()` + `Theme::change()` + `cx.refresh_windows()` |

### 落地设计

1. **`SettingsWindow` 新增字段** `initial_theme: AppTheme`，在 `new()` 里记录 `super::theme::current_theme()`（即打开对话框前的样式）。
2. **监听下拉选中事件**：`new()` 中用 `cx.subscribe_in(&theme_sel, window, |this, _state, ev, window, cx| ...)` 订阅 `SelectEvent::Confirm(Option<&'static str>)`（`gpui-component-1.0.0/src/select.rs:74-79` 在选中确认时 emit），回调里解析标签并调用「预览主题」函数。
3. **拆分 `theme.rs` 的 `apply_theme()`**：
   - `pub fn preview_theme(theme: AppTheme, cx: &mut App)`：只做 `set_theme(theme)` + `gpui_component::theme::Theme::change(theme_component_mode(theme), None, cx)` + `cx.refresh_windows()`；**绝不写盘**。
   - `pub fn apply_theme(theme: AppTheme, cx: &mut App)`：在 `preview_theme()` 基础上再 `super::config::save_theme(theme.code())`。
4. **`save()`** 继续调 `apply_theme(chosen_theme, cx)`；**`cancel_btn()`** 改为先调 `preview_theme(self.initial_theme, cx)`，再 `w.remove_window()`。

### 「取消」语义边界（定稿）

**「取消」的回滚只作用于主题，取消按钮整体语义不调整。**

- 核对现状：`cancel_btn()` 目前仅 `w.remove_window()`，不写盘；其余 tab（推流、录制、音频、快捷键、通用、高级）的改动都只停留在设置窗口自身的 `InputState` / `SelectState` 中，只有点「保存」才经 `save()` 落盘并应用到主应用——即**其它 tab 本来就是「取消即丢弃」**，不存在已经实时生效、需要反向撤销的副作用。
- 唯一例外是「外观 → 样式」：它在对话框未关闭时就已实时改变主窗口画面、全局主题状态和组件库主题，因此取消必须对该项做定向回滚，避免「配置仍是深色、界面却停在浅色」的不一致。
- 结论：只需给「取消」加一个定向动作 `preview_theme(initial_theme, cx)`，不引入全 tab 快照或通用撤销机制（过度设计）。

### 关键约束与风险

- **实时预览期间绝不能写 `prefs.json`**，否则「取消」无法回滚，且中途退出/崩溃会污染持久化配置。
- `cx.refresh_windows()` 必须覆盖主窗口与设置窗口，保证设置窗口自身（含左侧导航、下拉框）也同步换色；需确认 `gpui_component::theme::Theme::change` 在设置 window 上同样生效（当前 `apply_theme` 已用同一路径，风险低）。
- 多次来回切换（深色→浅色→深色→取消）应保持 `initial_theme` 不变，取消只回滚一次到最初值。
- 单测需补充：`preview_theme` 不改 `prefs.json`、`apply_theme` 才写盘、cancel 回滚到 `initial_theme`、模拟点击序列（打开→选浅色→预览生效→取消→回深色且磁盘仍为深色；再打开→选浅色→保存→磁盘为浅色）。

---

## 意图 2：浅色下预览区外围也改浅色

### 根因

`src/pcpush_ui/app.rs:2723` 预览区外围硬编码 `bg(rgb(0x0a0a14))`，上一轮刻意从 `LIGHT_PALETTE` 移除以保持深色衬底；而 `app.rs:2728` 画布框边框 `border_color(rgb(ACCENT))` 在浅色下已映射为炭黑 `#181818`。

```
炭黑边框 #181818 vs 深预览底 #0a0a14  → 1.11:1（几乎融进背景，边界看不出）
```

### 浅色层次与候选色值

现有浅色阶梯：主区/底部工作区 `#ffffff` → 侧栏/面板头/画布框 `#f7f7f7` → 分隔线 `#ebebeb` → 炭黑边框 `#181818`。

| 候选预览外围色 | vs 画布框 `#f7f7f7` | vs 主区 `#ffffff` | vs 炭黑边框 `#181818` | vs 分隔线 `#ebebeb` | 评价 |
|---|---|---|---|---|---|
| `#ffffff` | 1.07:1 | 1.00:1 | 17.76:1 | 1.19:1 | 与画布框几乎同色，层次最弱 |
| `#f7f7f7` | 1.00:1 | 1.07:1 | 16.57:1 | 1.11:1 | 与画布框完全同色，只能靠边框 |
| `#f2f2f2` | 1.04:1 | 1.12:1 | 15.86:1 | 1.06:1 | 仅差 5/255，肉眼基本看不出 |
| `#ebebeb` | 1.11:1 | 1.19:1 | 14.89:1 | 1.00:1 | 与分隔线同色，偏「线」不偏「舞台」 |
| **`#e5e5e5`** | **1.18:1** | **1.26:1** | **14.10:1** | **1.06:1** | **最佳**：比画布框深一档、舞台感明确又不发闷 |
| `#e0e0e0` | 1.23:1 | 1.32:1 | 13.45:1 | 1.11:1 | 偏灰暗，浅色主题里显重 |

**最佳建议：`#e5e5e5`**（中性浅灰，R=G=B=229）。理由：
1. 炭黑边框 vs `#e5e5e5` 达 **14.10:1**，彻底解决「边框与背景分不出」。
2. `#f7f7f7` 画布框 vs `#e5e5e5` 舞台 1.18:1，叠加炭黑边框形成双重界定。
3. 类似 Figma 的 `#e5e5e5` 画布 + 浅色画板，是成熟的「浅色编辑器 + 预览舞台」范式；亮度仍高，不抢视频内容。

### 落地方案（定稿）：`PREVIEW_BG` 常量方案

`rgb(0x0a0a14)` 在 `app.rs` 有 3 处用途：
- `2723`：预览区外围底
- `2745`：`rgba(0x0a0a14cc)` 缩放倍率角标底（当前配 `rgb(0xffffff)` 白字）
- `2991`：距离标注底（配 `rgb(0xe74c3c)` 红字，浅色映射后 `#d93c2e`）

**选定方案：`PREVIEW_BG` 主题常量**，不走 `preview_bg()` 函数分支，也不全局映射 `0x0a0a14`。

| 对比方案 | 为何不选 |
|---|---|
| 全局映射 `0x0a0a14 → 0xe5e5e5` | 三处一起变浅，角标白字消失、失去深色胶囊层次 |
| `preview_bg()` 函数分支 | 颜色值散落到表外 `if` 分支，形成第二套机制，脱离映射表校验 |

**按纯架构合理性选择 `PREVIEW_BG` 常量的理由：**

1. **保持单一数据源**：现有主题机制是「`app.rs` 定义语义常量（深色值）→ `theme.rs` 的 `LIGHT_PALETTE` 声明式映射 → 各处 `rgb(常量)` 取色」。`PREVIEW_BG` 进这套体系，配色仍集中在常量定义 + 映射表两处；函数分支则在表外另开一条逻辑，颜色值散落函数体。
2. **可校验、可审计**：现有配色校验从 `app.rs` 常量和 `theme.rs` 映射表自动提取（20/20 覆盖、13 项中性色、对比度阈值）。`PREVIEW_BG` 进表即自动纳入覆盖与对比度检查；函数分支是校验盲区。
3. **语义归属正确**：UI 代码应声明「我要预览舞台底色」(`rgb(PREVIEW_BG)`)，而不是「帮我算当前该用什么颜色」(`preview_bg()`)。取色策略属 theme 层，不属调用方；把颜色当数据而非行为，扩展后续主题时无需改 UI 调用点。
4. **与现有 300 处取色写法一致**：调用点统一为 `rgb(常量)`，无特例。

**具体落地：**

- `app.rs` 常量区新增 `pub const PREVIEW_BG: u32 = 0x0a0a14;`（预览舞台底色）。
- `app.rs:2723` 由 `bg(rgb(0x0a0a14))` 改为 `bg(rgb(PREVIEW_BG))`。
- `theme.rs` 的 `LIGHT_PALETTE` 新增 `(0x0a0a14, 0xe5e5e5) // PREVIEW_BG`。
- **关键：映射表按深色 RGB 值作键，无法区分同值的不同语义**。`0x0a0a14` 同时用于角标和距离标注，若它们继续走 `theme::rgb/rgba`，会随 `PREVIEW_BG` 一起变浅、白字消失。因此这两处必须显式声明为「固定深色、不参与主题映射」：改用 `gpui::rgb(0x0a0a14)` / `gpui::rgba(0x0a0a14cc)` 全路径（或在 `theme.rs` 提供 `fixed_rgb()` / `fixed_rgba()` 语义化入口），在调用点一眼可见「此处刻意不随主题变化」。不要为凑映射键唯一而臆造近似深色值。
- 视觉表现不变：浅色下预览舞台 `#e5e5e5`、炭黑边框 `#181818`（14.10:1）、深色角标胶囊 + 白字（深角标 vs 浅舞台 **15.63:1**，白字 vs 深角标 **19.69:1**），与 WorkBuddy 截图深色胶囊一致。
- **设置对话框「样式」下拉框仍只有「深色 / 浅色」两项**：`PREVIEW_BG` 只是内部配色常量，不参与 `THEME_STYLE_OPTIONS` 构造，界面不会多出任何选项。

代价：视频画面失去深色衬底，暗色视频边缘在浅灰底上不如深色底衬托得利落；但符合用户要的「全浅色」取向。

---

## 定稿状态与下一步

- 意图 1 已定稿：选中即实时预览（不写盘）、保存才持久化、取消仅定向回滚主题（其它 tab 维持取消即丢弃）。
- 意图 2 已定稿：`PREVIEW_BG` 常量方案（浅色舞台 `#e5e5e5` + 保留深色角标胶囊，下拉框仍只有深色 / 浅色两项）。
- 下一步：两项一并落地、自测并提交推送。
