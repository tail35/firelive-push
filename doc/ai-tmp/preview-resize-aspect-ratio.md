# 预览区拖句柄缩放：等比（aspect ratio）缺失检测与改造方案

> 记录时间：2026-12-21
> 状态：**已执行完成（最终行为：全部 8 个红色手柄默认等比，Shift 临时自由），全量测试 33 passed / 0 failed**
> 范围：`src/pcpush_ui/app.rs`、`src/pcpush_ui/types.rs`（另核对 gpui 0.3.0 `DragMoveEvent` / `MouseMoveEvent` API）
> 执行结果见文末 §5（初版）+ §6（最终修正：全手柄等比）。

---

## 0. 结论（先说结果）

| 检查项 | 结论 |
|---|---|
| 拖 8 个缩放手柄是否等比 | ❌ **完全没有等比约束**，宽和高各自独立跟随 dx / dy |
| 拖红边框 / 导航线是否等比 | ❌ 红边框本身**不可缩放**（点击=Move 移动源）；4 条导航线是**纯视觉指示，无交互**，拖不动 |
| 是否有 Shift 临时锁定 | ❌ 全仓无 `modifiers.shift` 相关处理 |
| 是否有锁定开关 / 配置 | ❌ `PcpushSource` / `DragState` 均无 aspect 字段 |
| 是否可通过 API 实现 | ✅ 可行：`DragMoveEvent.event.modifiers.shift` 可用（gpui 0.3.0 `MouseMoveEvent.modifiers: Modifiers`） |

**一句话**：用户看到的"不等比"是真实存在的，根因在 `app.rs:2715-2721` 的 resize handler——宽只由 dx 算、高只由 dy 算，角手柄也只是两轴各自算，没有任何 aspect 参与。

---

## 1. 证据链（代码定位）

### 1.1 Resize handler：无等比（`app.rs:2706-2725`）

```rust
.on_drag_move::<SourceDragResize>(cx.listener(|app, e: &DragMoveEvent<SourceDragResize>, _w, cx| {
    if let Some(ds) = app.drag_state.clone() {
        if let DragMode::Resize(h) = ds.mode {
            let (scale, ox, oy) = drag_coord_basis(app, e.bounds);
            if scale < 0.001 { return; }
            let cur_vx = (e.event.position.x.as_f32() - ox) / scale;
            let cur_vy = (e.event.position.y.as_f32() - oy) / scale;
            let start_vx = (ds.start_mx - ox) / scale;
            let start_vy = (ds.start_my - oy) / scale;
            let dx = cur_vx - start_vx; let dy = cur_vy - start_vy;
            let (mut nx, mut ny, mut nw, mut nh) = (ds.orig_x, ds.orig_y, ds.orig_w, ds.orig_h);
            if matches!(h, ResizeHandle::R | ResizeHandle::TR | ResizeHandle::BR) { nw = ds.orig_w + dx; }
            if matches!(h, ResizeHandle::L | ResizeHandle::TL | ResizeHandle::BL) { nx = ds.orig_x + dx; nw = ds.orig_w - dx; }
            if matches!(h, ResizeHandle::B | ResizeHandle::BL | ResizeHandle::BR) { nh = ds.orig_h + dy; }
            if matches!(h, ResizeHandle::T | ResizeHandle::TL | ResizeHandle::TR) { ny = ds.orig_y + dy; nh = ds.orig_h - dy; }
            app.update_source_rect(&ds.source_id, nx, ny, nw, nh);
            cx.notify();
        }
    }
}))
```

- `nw` 只受 `dx` 影响，`nh` 只受 `dy` 影响，**互不相关**。
- 角手柄（TL/TR/BL/BR）虽然同时改 x/y 和 w/h，但仍是两轴独立位移，不会产生等比结果。
- 唯一约束在 `update_source_rect`（`app.rs:1591-1599`）：`w.max(32.0) as u32` / `h.max(32.0) as u32`，只是最小尺寸，与比例无关。

### 1.2 数据结构无比例字段

- `DragState`（`types.rs:423-434`）：仅 `source_id / mode / start_mx / start_my / orig_x / orig_y / orig_w / orig_h`。
- `ResizeHandle`（`types.rs:410-412`）：TL/TR/BL/BR/T/B/L/R 共 8 个。
- `PcpushSource`（`types.rs:122-134`）：`x/y/width/height`，无 aspect / lock 字段。

### 1.3 "红线"到底是什么（澄清用户口径）

| 元素 | 代码位置 | 能否拖拽 | 说明 |
|---|---|---|---|
| 红边框 `border_2` | `app.rs:2754` | ⚠️ 点它 = 点源 body = **Move（移动）**，不缩放 | 边框不是缩放控件 |
| 8 个红色实心方块手柄 | `app.rs:2800-2822` | ✅ 挂 `SourceDragResize` | **唯一能缩放的入口，问题就在这里** |
| 4 条红色导航线 | `app.rs:2833-2836` | ❌ 无 id / 无 handler | 纯视觉指示，拖不动 |
| 4 个 `xxxpx` 距离标注 | `app.rs:2838-2848` | ❌ 纯视觉 | — |

交互只挂在 Ghost 层两处（`app.rs:2765-2782`、`:2805-2819`）：源 body 的 `Move`、手柄的 `Resize`。所以"拖红线"如果指红边框或导航线，实际发生的是**移动**或**无响应**；等比问题只发生在 8 个方块手柄上。

---

## 2. 改造方案

### 2.1 推荐方案：角手柄默认等比 + 边手柄自由 + Shift 反转（对齐 OBS）

> ⚠️ **本节为初版方案，已被 §6 修正**：用户实机确认 OBS 是"**所有红手柄拖动都等比**"，最终实现见 §6。保留本节作为决策记录。

初版假设 OBS 行为：拖角手柄保持源固有比例，拖边手柄自由拉伸；按住 Shift 临时反转。

#### 改动点清单

| # | 文件 | 位置 | 改动 |
|---|---|---|---|
| 1 | `types.rs` | `DragState` | 新增 `aspect: f32`（拖拽开始时锁定的比例，由辅助函数算好传入） |
| 2 | `app.rs` | `on_mouse_down` 手柄处（`:2807-2817`） | 初始化 `DragState` 时填入 `aspect` |
| 3 | `app.rs` | resize handler（`:2715-2721`） | 按角/边手柄分支，用 `aspect` 推导另一边 |
| 4 | `app.rs` | 新增辅助函数 `source_aspect()` | 取源固有比例（见 2.2） |
| 5 | （可选）`types.rs` + 属性面板 | `PcpushSource.config` | 加 `lock_aspect: bool` 开关，默认 true |
| 6 | （可选）右键菜单 | `open_preview_scale_menu` | 加"锁定宽高比"菜单项 |

#### 核心算法（伪代码，可直接落地）

```rust
// 手柄按下时：锁定比例 = 源固有比例（失败回退到当前矩形比例）
let aspect = source_aspect(app, s, sw, sh);
app.drag_state = Some(DragState { /* ... */ aspect, .. });

// resize handler：
let shift = e.event.modifiers.shift;
// OBS 规则：角手柄默认等比，Shift 反转；边手柄默认自由，Shift 反转
let lock = match h {
    ResizeHandle::TL | ResizeHandle::TR | ResizeHandle::BL | ResizeHandle::BR => !shift,
    _ => shift,
};

let (mut nx, mut ny, mut nw, mut nh) = (ds.orig_x, ds.orig_y, ds.orig_w, ds.orig_h);

if lock {
    let aspect = ds.aspect.max(0.001);
    // --- 角手柄：对角固定为锚点，鼠标位移投影到对角线 ---
    let (ax, ay) = match h {
        ResizeHandle::BR => (ds.orig_x, ds.orig_y),                         // 锚左上
        ResizeHandle::BL => (ds.orig_x + ds.orig_w, ds.orig_y),             // 锚右上
        ResizeHandle::TR => (ds.orig_x, ds.orig_y + ds.orig_h),             // 锚左下
        ResizeHandle::TL => (ds.orig_x + ds.orig_w, ds.orig_y + ds.orig_h), // 锚右下
        _ => (ds.orig_x, ds.orig_y),
    };
    let target_w = (cur_vx - ax).abs().max(32.0);
    let target_h = (cur_vy - ay).abs().max(32.0);
    // 取能覆盖鼠标位移的较大者，另一边按 aspect 推导（避免拖一角画面缩得比鼠标慢）
    nw = target_w.max(target_h * aspect);
    nh = (nw / aspect).max(32.0);
    nw = nh * aspect;
    // 按手柄方位摆放锚点
    nx = match h { ResizeHandle::BR | ResizeHandle::TR => ax, _ => ax - nw };
    ny = match h { ResizeHandle::BR | ResizeHandle::BL => ay, _ => ay - nh };

    // --- 边手柄等比（Shift 时）：改一边，另一边按 aspect，中心不变 ---
    // T/B：nh 由 dy 定，nw = nh*aspect，nx = orig_x + (orig_w-nw)/2
    // L/R：nw 由 dx 定，nh = nw/aspect，ny = orig_y + (orig_h-nh)/2
} else {
    // 原逻辑：自由拉伸（保持现有行为）
}
app.update_source_rect(&ds.source_id, nx, ny, nw, nh);
```

> 注意 `update_source_rect` 内 `max(32.0) as u32` 会**破坏比例**（两边分别 clamp）。等比分支内部已保证 `nw/nh >= 32`，clamp 不会触发；但建议在等比分支里额外保证 `nw >= 32.0 && nh >= 32.0`，且 `as u32` 前用 `round()` 减少 1px 抖动。

### 2.2 比例从哪来（关键设计点）

| 源类型 | 固有比例来源 | 可用性 |
|---|---|---|
| Camera | `CameraProps.width / height`（`types.rs:170-171`） | ✅ 有（请求分辨率） |
| Screen | `VideoFrame.width / height`（`streaming/mod.rs:50-53`，真实捕获帧） | ✅ 有 |
| Video（本地文件） | `VideoFrame.width / height`（从 `video_previews[id].video` 取最新帧） | ✅ 有（需从 `latest` 帧读） |
| Image | `ImageProps` 无尺寸字段 | ❌ 无 → 回退到当前矩形 `orig_w/orig_h` |
| Color / Text 等 | 无固有比例 | 回退到当前矩形 |

建议辅助函数：

```rust
fn source_aspect(app: &PcpushApp, s: &PcpushSource, fallback_w: f32, fallback_h: f32) -> f32 {
    let frame_wh = match s.source_type {
        SourceType::Camera => app.cam_previews.get(&s.id).and_then(|c| c.latest.lock().ok())
            .and_then(|g| g.as_ref().map(|f| (f.width, f.height))),
        SourceType::Screen => app.screen_previews.get(&s.id).and_then(|c| c.latest.lock().ok())
            .and_then(|g| g.as_ref().map(|f| (f.width, f.height))),
        #[cfg(feature = "live")]
        SourceType::Video => app.video_previews.get(&s.id).and_then(|v| v.video.lock().ok())
            .and_then(|g| g.as_ref().map(|f| (f.width, f.height))),
        _ => None,
    };
    match frame_wh {
        Some((w, h)) if w > 0 && h > 0 => w as f32 / h as f32,
        _ => fallback_w / fallback_h.max(1.0),
    }
}
```

**取舍说明**：
- 若用户要"永远按视频原生比例"，用固有比例（上表）。
- 若源已被拉变形、希望"锁定当前看到的比例"，直接用 `orig_w/orig_h` 更简单，但会固化错误比例。
- 推荐：默认用固有比例，Image/Color 回退到当前矩形。

### 2.3 备选方案（按需求强度递减）

| 方案 | 内容 | 适用 |
|---|---|---|
| A（最小） | 只给角手柄加等比，比例取 `orig_w/orig_h`，不动数据结构 | 想最小改动、快速修 |
| B（推荐） | 2.1 + 2.2 完整方案，Shift 反转 | 对齐 OBS |
| C（完整） | B + `lock_aspect` 持久化 + 属性面板 / 右键菜单开关 | 需要用户可控 |

---

## 3. 风险与注意点

1. **Lock 源**：`s.locked` 目前只在列表 UI 层控制，拖拽 handler 未检查 `locked`（历史行为）。等比改造不必顺带改这个，避免范围扩大。
2. **Ghost / Solid 三层**：手柄在 Ghost 层挂交互、Solid 层纯视觉。等比只改 `drag_state` 与 `update_source_rect` 入参，渲染层不用动。
3. **坐标基准**：`drag_coord_basis` 统一 `gw/1920`，角/边手柄算出的 nx/ny 仍是虚拟坐标，直接传给 `update_source_rect` 即可，无需额外 DPR 换算。
4. **`as u32` 抖动**：等比分支建议 `round()` 后再转，避免 1px 跳变。
5. **最小尺寸**：`update_source_rect` 的 `max(32.0)` 是最后兜底，等比分支内先保证下限，防止比例被 clamp 破坏。

---

## 4. 验收标准（改完后）

- [x] 拖角手柄：宽高按固定比例变化，红框始终保持源固有比例（Camera/Screen/Video 用真实帧比例）。— 单测 4 项 + 模拟拖拽验证
- [x] 拖**全部 8 个手柄**（四角 + 四边）：默认等比放大/缩小。— 最终行为见 §6，`all_eight_handles_lock_aspect_by_default` 等 14 项通过
- [x] 按住 Shift：临时解锁为自由拉伸（四角 + 四边通用）。— `shift_unlocks_any_handle_to_free_resize` 通过
- [x] Image / Color 源：回退到当前矩形比例，等比生效。— `source_aspect` 回退 + `aspect_falls_back` 单测通过
- [x] 缩到最小尺寸时比例不被 clamp 破坏（无"卡住只缩一边"）。— `min_size_clamp` + `single_axis_shrink` 通过
- [x] 标记不进推流（录制回放画面无标记）——保持既有约束不变。— 本次仅改标记层的 drag 入参，未触碰合成/推流链路
- [x] `cargo check` 零错误。

---

## 5. 执行结果（2026-12-21 12:34）

### 5.1 实际改动文件

| 文件 | 改动 |
|---|---|
| `src/pcpush_ui/types.rs` | 新增 `ResizeHandle::is_corner()`、`RESIZE_MIN_SIZE`、`fit_aspect()`、纯函数 `compute_resize_rect()`；`DragState` 新增 `aspect: f32`；新增 `#[cfg(test)] mod resize_aspect_tests`（11 项测试） |
| `src/pcpush_ui/app.rs` | 新增 `source_aspect()`（优先视频帧真实比例，回退当前矩形）；两处 `DragState` 初始化补 `aspect`；resize handler 改用 `compute_resize_rect` + Shift 反转规则；`update_source_rect` 的 `as u32` 改 `round() as u32` 消 1px 抖动 |

### 5.2 测试结果

```
cargo test --bin firepush  →  test result: ok. 30 passed; 0 failed
cargo check                →  Finished `dev` profile
```

自动化测试 11 项（本次新增）：四角手柄等比+锚点、Shift 边手柄等比+中心固定、自由拉伸回归、最小尺寸 clamp、比例回退、取整后比例容差、模拟拖拽序列、单轴缩小。

人工模拟拖拽核对（`640×360 @ (400,200)`，16:9）：

| 手柄 | 位移 | 结果 | 比例 | 锚点行为 |
|---|---|---|---|---|
| BR | dx=+320 | 960×540 @ (400,200) | 1.7778 | 左上固定 ✓ |
| BR | dy=+180 | 960×540 @ (400,200) | 1.7778 | 左上固定 ✓ |
| BR | dx=-300 | 340×191 @ (400,200) | 1.7778 | 左上固定 ✓ |
| TL | dx=+320 | 320×180 @ (720,380) | 1.7778 | 右下固定 ✓ |
| TR | dy=+180 | 320×180 @ (400,380) | 1.7778 | 左下固定 ✓ |
| BL | dy=+180 | 960×540 @ (80,200) | 1.7778 | 右上固定 ✓ |

### 5.3 过程中发现并解决的问题

1. **E0063 缺字段**：`DragState` 加 `aspect` 后两处初始化未补 → 已补（Move 填 1.0 忽略，Resize 填 `source_aspect`）。
2. **2 个测试用例写错（非算法 bug）**：
   - TL 手柄 `dy=-300`（向上拖）实为放大而非缩小 → 测试改为 `dy=+300`。
   - 比例回退用例 `(w=0,h=180)` 时 `w/h.max(1)=0` 才触发 16:9 回退 → 用例改为该输入。
3. **`as u32` 截断抖动**：等比产生 f32（如 191.2）截断破坏比例观感 → 改 `round()`。
4. **live feature 编译失败**：本机无 vcpkg / ffmpeg 系统库，`ffmpeg-sys-next` build script 失败——**环境依赖，与本次改动无关**；默认 feature 构建与测试均通过。`#[cfg(feature="live")]` 分支的 `VideoFrame.width/height` 字段访问已核对源码确认正确。

### 5.4 未做（按方案标记为可选）

- 属性面板 / 右键菜单的 `lock_aspect` 持久化开关（方案 2.3 的 C 档）：本次采用 OBS 默认规则（角等比 / 边自由 / Shift 反转），无需用户配置即可工作，开关留待有明确需求时再加。

---

## 6. 最终修正：全部 8 个红色手柄默认等比（2026-12-21 19:14）

### 6.1 用户反馈与根因

用户实机反馈：**"OBS 只要拖动红手柄都是等比放大和缩小"**——初版把"角等比 / 边自由"当成 OBS 规则是错的。

根因定位在 `app.rs` resize handler 初版实现：

```rust
// 初版（错）：边手柄默认自由，只有按 Shift 才等比
let lock_aspect = if h.is_corner() { !shift } else { shift };
```

`compute_resize_rect` 里四边手柄的等比分支早已写好（`lock=true` 时改一边、另一边按 aspect、中心不动），但 UI 调用处给边手柄传了 `lock=false`，所以永远走自由分支。这是**接线错误，不是算法缺失**。

### 6.2 本次改动

| 文件 | 改动 |
|---|---|
| `src/pcpush_ui/app.rs:2741-2743` | `lock_aspect = !e.event.modifiers.shift`：**所有手柄默认等比，Shift 临时解锁自由**（四角 + 四边通用） |
| `src/pcpush_ui/types.rs` | 更新 `compute_resize_rect` 文档注释；新增 3 项测试（8 手柄全覆盖等比+锚点、边手柄等比缩小、Shift 任意手柄自由）；2 项边手柄测试改名去掉 "with_shift" |

### 6.3 最终行为（对齐 OBS）

| 手柄 | 默认（不按键） | 按住 Shift |
|---|---|---|
| 四角 TL/TR/BL/BR | 等比，对角锚点固定 | 自由拉伸 |
| 四边 T/B/L/R | 等比，对边锚点固定、另一轴居中 | 自由拉伸 |

比例来源不变：Camera/Screen/Video 取最新帧真实分辨率，Image/Color 回退当前矩形比例，再兜底 16:9。

### 6.4 测试结果

```
cargo test --bin firepush  →  test result: ok. 33 passed; 0 failed
cargo check                →  Finished `dev` profile
```

等比相关自动化测试 **14 项**（本次新增 3 项，累计 14 项）全绿，包括：
- `all_eight_handles_lock_aspect_by_default`：8 手柄逐个断言比例锁定 + 各自锚点不漂移
- `edge_handles_shrink_with_aspect_locked`：R 向左、B 向上等比缩小
- `shift_unlocks_any_handle_to_free_resize`：Shift 下角/边手柄均自由
- 原 11 项（四角锚点、边手柄中心、最小尺寸、比例回退、取整容差、逐帧模拟拖拽等）

### 6.5 人工模拟拖拽核对（独立复算，源 640×360 @ (400,200)，16:9）

| 手柄 | 位移 | 结果 (x,y,w,h) | w/h | 锚点 |
|---|---|---|---|---|
| TL | dx=-100, dy=-56.25 | 300, 143.8, 740, 416.2 | 1.7778 | 对角 (1040,560) ✓ |
| TR | dx=+100, dy=-56.25 | 400, 143.8, 740, 416.2 | 1.7778 | 对角 (400,560) ✓ |
| BL | dx=-100, dy=+56.25 | 300, 200, 740, 416.2 | 1.7778 | 对角 (1040,200) ✓ |
| BR | dx=+100, dy=+56.25 | 400, 200, 740, 416.2 | 1.7778 | 对角 (400,200) ✓ |
| L | dx=-100 | 300, 171.9, 740, 416.2 | 1.7778 | 对边 x=1040，中心 y=380 ✓ |
| R | dx=+100 | 400, 171.9, 740, 416.2 | 1.7778 | 对边 x=400，中心 y=380 ✓ |
| T | dy=-56.25 | 350, 143.8, 740, 416.2 | 1.7778 | 对边 y=560，中心 x=720 ✓ |
| B | dy=+56.25 | 350, 200, 740, 416.2 | 1.7778 | 对边 y=200，中心 x=720 ✓ |
| R（缩小） | dx=-300 | 400, 284.4, 340, 191.2 | 1.7778 | 对边 x=400，中心 y=380 ✓ |
| B（缩小） | dy=-180 | 560, 200, 320, 180 | 1.7778 | 对边 y=200，中心 x=720 ✓ |

10 组数据比例全部恒为 1.7778，锚点零漂移。
