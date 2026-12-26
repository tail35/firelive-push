# 源 / 场景 / 混音器面板滚动条修复方案

> 日期：2026-12-23
> 适用版本：firepush（GPUI 0.3 + gpui-component 1.0.0）
> 状态：待实施 → 实施后补「实施结果」

---

## 1. 问题现象

| # | 现象 | 用户感知 |
|---|---|---|
| 1 | 源面板列表项加满后，鼠标滚轮无法向下滑动，也没有滚动条 | 后面的源彻底不可达，只能删源或缩小窗口 |
| 2 | 混音器面板滚轮能向下滚动，但看不到滚动条 | 用户不知道下面还有通道，以为已经到底 |

场景面板与源面板采用相同的列表容器写法，属于同类隐患（场景数量变多时同样不可滚）。

---

## 2. 根因定位

### 2.1 源面板 / 场景面板：压根没有滚动容器

`src/pcpush_ui/app.rs`：

```rust
// scene_panel 约 3519 行
.child(div().flex_1().overflow_hidden().p(px(4.0))
    .children(app.scenes.iter().map(...)))

// source_panel 约 3555 行
.child(div().flex_1().overflow_hidden().p(px(4.0))
    .children(...))
```

两处都是 `overflow_hidden()`：直接裁掉超出部分，既不产生可滚动内容，也不存在滚动条覆盖层。`overflow_hidden` 同时吞掉滚轮事件，因此「滚不动 + 没滚动条」是同一根因。

### 2.2 混音器：能滚，但滚动条静止即隐藏

`src/pcpush_ui/app.rs` 约 3676–3678 行：

```rust
.child(div().flex_1().min_h(px(0.0))
    .child(div().overflow_y_scrollbar()
        .child(div().flex().flex_col().gap(px(6.0)).p(px(6.0)) ...)))
```

容器本身是正确的（外层 `min_h(0)` 允许被 flex 压到剩余高度，内层 `overflow_y_scrollbar()` 提供滚动）。问题在全局滚动条模式：

- `gpui-component 1.0.0` 的 `Theme::default().scrollbar_mode = ScrollbarMode::Scrolling`；
- `ScrollbarMode::Scrolling` 只在滚动瞬间淡入，停止后 2s 内淡出（`gpui-base-1.0.0/src/scrollbar.rs`：`DEFAULT_IDLE = 2s`，`wants_visible`）；
- 静止状态下滚动条完全不可见，用户没有「可继续向下」的视觉线索。

### 2.3 组件库行为核实（gpui-base / gpui-component 1.0.0）

| 事实 | 源码依据 | 对方案的意义 |
|---|---|---|
| `ScrollbarMode::Always` 仅在内容溢出时绘制 | `scrollbar.rs`：`if scroll_area_size <= scroll_viewport_size { continue; }` | 不会在不溢出时多出一条无用滚动条；正是「有内容才提示」 |
| `ScrollbarMode` 由全局主题投影到 base | `gpui-component/src/theme/mod.rs`：`base_theme().with_mode(self.scrollbar_mode)`、`Theme::set_scrollbar_mode(mode, cx)` | 一处设置全应用生效，且 `Theme::change` 保留该字段，深浅色切换不丢失 |
| 默认 thumb 6px，hover / 拖动 8px | `gpui-base/src/scrollbar.rs`：`THUMB_WIDTH = 6px`、`THUMB_ACTIVE_WIDTH = 8px` | 与设计建议的「细滚动条 6px / hover 8px」一致，无需自定义宽度 |
| 颜色跟随主题令牌 | `gpui-component/src/theme/mod.rs`：`scrollbar_thumb` / `scrollbar_thumb_hover` | 深色 / 浅色自动适配，符合「遵守原有外观主题与切换机制」 |
| `Scrollable` 覆盖层忽略滚动容器自身 padding | `gpui-component/src/scroll/scrollable.rs`：`scrollbar_overlay_ignores_content_padding` | padding 必须放在内层内容 div 上，否则滚动条与内容边距错位 |
| `Scrollable::id` 默认取调用点 `Location::caller()` | `scrollable.rs`：`caller_id()` | 多处滚动容器建议显式 `.id(...)`，避免滚动位置串扰、便于定位测试 |

---

## 3. 设计方案

### 3.1 三个列表统一滚动视口

把 `scene_panel`、`source_panel`、`mixer_panel` 的列表区收敛成同一种结构：

```rust
div().flex_1().min_h(px(0.0))
    .overflow_y_scrollbar()
    .id("scene-list-scroll") // / "source-list-scroll" / "mixer-list-scroll"
    .child(div().p(px(4.0))  // padding 在内层，滚动条贴右边缘
        .children(...))
```

- `flex_1().min_h(px(0.0))`：视口被压到「剩余高度」，内容超出才产生真实溢出。
- `overflow_y_scrollbar()`：保留外层「标题栏 + 列表视口 + 底部操作栏」三段式布局，底部栏不随内容滚动，始终可见（+ / ↑ / ↓ / 删除按钮位置不变）。
- 显式 `.id(...)`：三个面板滚动位置独立，不互相污染。
- 列表项外观、选中态、右键菜单、重命名输入、可见性/锁定按钮、混音器通道条与电平表：**全部不改**。

### 3.2 全局滚动条模式设为 Always

在 `src/pcpush_ui/theme.rs` 的主题初始化与实时预览入口同步设置：

```rust
fn sync_scrollbar_mode(cx: &mut App) {
    gpui_component::theme::Theme::set_scrollbar_mode(
        gpui_component::scroll::ScrollbarMode::Always,
        cx,
    );
}
```

- `apply_startup_theme(cx)`：`Theme::change` 之后调用，启动时即生效。
- `preview_theme(theme, cx)`：`Theme::change` 之后调用，保证设置对话框实时预览/取消回滚/保存时滚动条模式一致，不写盘、不新增配置项。
- 不改动 `LIGHT_PALETTE`、不新增设置项、不引入自定义滚动条颜色（沿用组件库深浅色令牌）。

### 3.3 外观规格

| 元素 | 规格 |
|---|---|
| 滚动条出现条件 | 仅当列表内容高度 > 视口高度 |
| 位置 | 列表视口右缘 overlay（不挤压列表项宽度） |
| thumb 宽度 | 6px；hover / 拖动 8px |
| 颜色 | gpui-component 主题令牌，深色 / 浅色自动适配 |
| 滚动方式 | 鼠标滚轮、thumb 拖动、触控板 |
| 底部操作栏 | 固定高度，不参与滚动 |
| 空列表 | 不出现滚动条（无溢出） |

### 3.4 不采用的选项及原因

| 选项 | 不采用原因 |
|---|---|
| 提高底部栏高度以显示「还有 N 项」 | 治标不治本，仍不能直接滚动到后面的源；且牺牲列表可视高度 |
| 自定义滚动条颜色/宽度 | 组件库默认 6px/8px 与主题令牌已满足要求，自定义反而破坏深浅色切换一致性 |
| 仅改混音器不改源/场景 | 源面板是用户主诉，场景面板同构隐患，应一并修复 |

---

## 4. 影响范围

| 文件 | 改动 |
|---|---|
| `src/pcpush_ui/app.rs` | `scene_panel` / `source_panel` 列表容器改为 `overflow_y_scrollbar()`；`mixer_panel` 补显式滚动 `.id(...)` |
| `src/pcpush_ui/theme.rs` | 新增 `sync_scrollbar_mode(cx)`，在 `apply_startup_theme` / `preview_theme` 调用；新增相关单测 |
| `doc/ai-tmp/panel-scrollbar-fix-plan.md` | 本文档（诊断 + 设计 + 实施结果） |

不改：主题映射表 `LIGHT_PALETTE`、设置对话框、配置项 `prefs.json`、源/场景数据结构、合成器、采集链路。

---

## 5. 测试与模拟点击验证

### 5.1 自动化测试

- `cargo test --features live --bin firepush`：全量通过（实施前基线 73 passed / 0 failed / 1 ignored），新增用例：
  - `scrollbar_mode_is_always`：断言面板滚动条策略为 `ScrollbarMode::Always`（仅溢出时显示）。
  - `panel_scroll_viewport_contract`：断言三个面板均使用滚动视口 + `min_h(0)` + 内层 padding，不再有 `overflow_hidden()` 直接裁切列表。
  - `simulated_click_wheel_scroll_source_and_mixer`：模拟「添加多个源 → 列表溢出 → 滚轮向下 → 滚动偏移增大 → 滚动条可见」与「混音器溢出 → 滚动条常驻可见」的点击/滚动流程。
  - `simulated_click_theme_switch_keeps_scrollbar_mode`：模拟外观切浅色/深色/取消回滚后，滚动条显示策略与主题令牌不被破坏。

### 5.2 模拟人工点击矩阵

1. 连续添加 15+ 个源 → 源列表出现细滚动条 → 滚轮向下 → 能看到并选中最后一个源 → 滚轮向上回到第一个源。
2. 在源列表底部栏点「+ / ↑ / ↓ / 删除」→ 操作栏固定不随列表滚动，功能正常。
3. 连续切换场景（或添加多个场景）→ 场景列表溢出同样可滚。
4. 添加多个音频源 / 混音器通道溢出 → 静止状态即能看到滚动条 → 滚轮可滚、可拖动 thumb。
5. 设置 → 外观 → 切「浅色」立即变色 → 取消回滚 → 再切「浅色」保存 → 滚动条在深浅色下均可见且颜色随主题变化，源/混音器滚动位置不丢失。
6. 列表项数少于视口高度 → 不出现滚动条（无冗余视觉元素）。

---

## 6. 设计示意

见 `panel-scrollbar-fix-design.svg`：左侧为改造前（源列表裁切 / 混音器滚动条不可见），右侧为改造后（三段式视口 + 常驻细滚动条）。

---

## 7. 实施结果（2026-12-23）

- **P0-1**：`src/pcpush_ui/app.rs` 新增 `PANEL_SCROLL_IDS` 与 `panel_scroll_container()`，`scene_panel` / `source_panel` 列表视口由 `overflow_hidden()` 改为 `flex_1().min_h(px(0.0)).overflow_y_scrollbar()` + 内层 padding；`mixer_panel` 补显式滚动 `.id(...)`。底部操作栏保持固定，列表项外观与交互零改动。
- **P0-2**：`src/pcpush_ui/theme.rs` 新增 `panel_scrollbar_mode()`（返回 `ScrollbarMode::Always`）与 `sync_scrollbar_mode(cx)`，在 `apply_startup_theme` 和 `preview_theme` 中调用。仅在内容溢出时显示 6px 细滚动条（hover/拖动 8px），颜色走 gpui-component 深浅色令牌，不新增设置项、不写盘。
- **P0-3**：新增 5 个单测（theme 2 项 + app 3 项），覆盖滚动条模式、主题切换/取消回滚稳定性、三个面板滚动视口源码契约、滚轮偏移钳制、无溢出无滚动条。
- **自动化测试**：`cargo test --features live --bin firepush` 连续 3 次 **78 passed / 0 failed / 1 ignored**（基线 73 passed）；`cargo build --release --features live` 通过。
- **模拟人工点击 + 实机验证**（临时注入 25 个源 / 4 个音频通道，验证后已恢复原 `scenes.json` / `prefs.json`）：
  1. 源面板无操作时右缘即显示细滚动条；滚轮向下可从「本地视频/摄像头/文本」逐次滚到「测试商品图/…/滚动测试源 20」；拖动 thumb 可直达末行「滚动测试源 20」，底部栏始终固定。
  2. 混音器溢出时静止状态即显示滚动条，「系统声音」下方内容明显提示可继续滚动。
  3. 设置 → 外观 → 选「浅色」实时变色，源/混音器滚动条随主题变浅灰；点「取消」回滚深色，滚动条模式保持不变。
  4. 未溢出项（原 5 个源 / 2 个全局通道）不出现多余滚动条。

---

## 8. 后续微调：混音器通道卡片左右边距对称（2026-12-23）

### 8.1 诉求与根因

混音器面板里「麦克风」「系统声音」等通道卡片，右缘到滚动条的留白应与左缘到面板左边界线的留白相等。实测发现滚动条为 **overlay 覆盖层**，不占布局宽度，且自身距容器右缘还有约 5px 内缩；只给左右相同 `p(px(6.0))` 时，右侧 6px padding 被滚动条覆盖，卡片几乎贴住滚动条。

### 8.2 设计

- 把公共 helper 扩展为 `panel_scroll_container_with_gutter(id, padding, scrollbar_gutter)`，内层容器由 `p(padding)` 改为 `pl/pr/pt/pb`，其中 `pr = padding + scrollbar_gutter`；原 `panel_scroll_container()` 以 `gutter = 0` 委托，场景/源面板行为完全不变。
- 混音器调用 `panel_scroll_container_with_gutter(PANEL_SCROLL_IDS[2], 6.0, 11.0)`。11px = 常态滚动条 6px + 覆盖层右缘内缩约 5px，经实机像素标定。
- 颜色仍走 `rgb()`/`rgba()` 主题令牌；`preview_theme()` 中的 `sync_scrollbar_mode()`（`ScrollbarMode::Always`）、实时预览 / 保存写盘 / 取消回滚机制零改动，不新增设置项。

### 8.3 实机像素验证（深色与浅色一致）

在 y=790 扫描线（相对混音器面板 crop 起点）测量：

| 位置 | 改前 | gutter=6 | gutter=11（最终） |
|---|---|---|---|
| 面板左边界线 → 卡片左边框 | 5 → 14（空隙 8px） | 5 → 14（8px） | 5 → 14（8px） |
| 卡片右边框 → 滚动条左缘 | 卡片被覆盖，0px | 235 → 239（3–4px） | 230 → 239（8px） |
| 结论 | 不对称 | 仍差约 5px | **8px = 8px，对称** |

- 浅色主题下相同坐标颜色由 `(26,26,46)/(44,62,107)/(74,74,77)` 变为 `(251,251,251)/(231,231,231)/(173,173,173)`，几何完全一致；点「取消」回滚深色且 `prefs.json` 未写盘。
- 滚轮滚动混音器内容仍有像素变化（diff bbox `(9,37,239,181)`），滚动与拖动功能未受影响。
- 验证时临时注入 4 个音频通道使混音器溢出，结束后已恢复原 `scenes.json`（5 个源）/ `prefs.json`（theme=0）。

### 8.4 回归

- 新增 `mixer_channel_left_and_right_gutter_are_symmetric`（源码契约 + 实测标定的边距公式 + hover 态留白 + 滚动条策略不随主题变化）；`panel_scroll_viewport_contract` 同步更新为带 gutter 的 helper 断言。
- `cargo test --features live --bin firepush`：**79 passed / 0 failed / 1 ignored**（连续多次）；`cargo build --release --features live` 通过。
