# 点击预览空白取消选中（红框/激活态消失）修复记录

> 记录时间：2026-12-21 23:35（23:38 补完整人工点击序列测试）
> 状态：**已修复，`cargo test --features live` 49 passed / 0 failed，`cargo build --release --features live` 成功**
> 范围：`src/pcpush_ui/app.rs`

---

## 1. 问题

选中源（红框 + 8 手柄出现）后，鼠标在别处点击，焦点/注意力离开预览区，但红框和激活态不消失，永久粘在源上。

## 2. 根因

`active_source_id` 是红框 + 手柄的唯一驱动源（`app.rs:2825` `if selected && layer != Picture` 画红框），但其写入点全是 `Some(id)`：

- 点源 body（2841）、点手柄（2884）、右键菜单（3333）、`set_active_source`（2303）、add_source（1588/2142/2234）

唯一的 `= None` 在 `del_source`（2248）。**全仓没有任何"点击空白/失焦时取消选中"的逻辑**——那些 `on_mouse_down_out` 清的都是菜单和重命名，与选中态无关。所以红框一旦出现就永久粘住，只能靠点选另一个源转移或删源才消失。

对比 hover 蓝框（`hover_source_id`）：`on_mouse_exit` 会清空（2747），所以蓝框行为正常、红框不正常——两者机制独立。

## 3. OBS 参考行为（源码佐证）

OBS `OBSBasicPreview::DoSelect` + `select_one`：

```cpp
OBSSceneItem item = GetItemAtPos(pos, true);   // 命中测试
obs_scene_enum_items(scene, select_one, item);
// select_one: obs_sceneitem_select(item, selectedItem == item);
// 点空白 → item=nullptr → 遍历所有源全部 select(false) → 红框消失
```

| 场景 | OBS 行为 |
|---|---|
| 点预览**画面内空白** | 取消选中，红框消失 ✅ |
| 点预览内的源 / 源列表 | 选中该源（同一份状态） |
| 点其它面板（混音器/控制栏/设置） | **不取消**，红框保持 |
| 窗口失焦 / Alt-Tab | **不取消** |
| 右键预览 | 保留选中 |

**决策**：只做"点画面内空白取消选中"一条，不做失焦取消、不做全界面取消（OBS 均不做）。用户描述的"焦点消失"实为 hover 蓝框随鼠标离开消失，与红框是两套机制。

## 4. 改动

### 4.1 纯函数 `blank_click_deselects()`（app.rs）

坐标级判定，无 GPUI 依赖，可单测：

```rust
fn blank_click_deselects(mx, my, box_ox, box_oy, gx, gy, gw, gh, sources) -> bool
```

- 由 `gw/1920` 得 scale，把窗口坐标反算为虚拟坐标 `vx/vy`
- 虚拟坐标越出画面有效区（黑边/留白）→ 返回 false（不取消）
- 命中任一可见源 → 返回 false（与 OBS hit-test 一致，双保险）
- 否则（画面内空白）→ 返回 true

### 4.2 接入预览框外层左键 handler（app.rs）

在原有"双击还原"之后追加：取当前场景可见源矩形 + `preview_geom` 几何，调用 `blank_click_deselects`，为真则 `active_source_id = None; cx.notify()`。

关键：源/手柄的 handler 已 `cx.stop_propagation()`，所以外层 handler **只会收到"点空白"事件**；再叠一层坐标判定双保险，且 `preview_geom` 已按当前档（FitWindow 特写 / Canvas 缩放平移）给出正确几何。

## 5. 验证

### 5.1 自动化测试（新增 8 项，`cargo test --features live` 49 passed / 0 failed）

| 测试 | 场景 | 期望 |
|---|---|---|
| `blank_click_empty_area_deselects` | 画面内源外空白 | 取消 ✅ |
| `blank_click_on_source_keeps_selection` | 源中心 | 保持 ✅ |
| `blank_click_on_source_edge_keeps_selection` | 源边界（含等号） | 保持 ✅ |
| `blank_click_outside_canvas_keeps_selection` | 画面左/下黑边 | 保持 ✅ |
| `blank_click_with_no_visible_source_deselects` | 空场景画面内 | 取消 ✅ |
| `blank_click_zero_size_geometry_keeps_selection` | 几何未布局 | 保持 ✅ |
| `blank_click_with_offset_geometry_deselects` | Canvas 档缩放平移后 | 空白取消/源保持 ✅ |
| `simulated_manual_click_sequence_deselect_state_machine` | **完整人工点击序列（8 步状态流转）** | 每步红框状态正确 ✅ |

`simulated_manual_click_sequence_deselect_state_machine` 模拟真实点击分发（命中源→源 handler 选中并 stop_propagation；未命中→外层 `blank_click_deselects` 判定），维护 `active` 状态机连续点击 8 步。

### 5.2 人工模拟手工点击序列（独立复算，8 步状态流转）

```
步骤  操作                 虚拟坐标      红框状态
1    点源A中心             (300,250)    源A      ← 选中
2    点画面空白            (800,300)    无       ← 取消
3    点源B中心             (1450,800)   源B      ← 选中（红框转移）
4    点源B边界             (1200,600)   源B      ← 保持
5    点画面左黑边          (-50,300)    源B      ← 保持
6    点源B内部             (1400,700)   源B      ← 保持
7    再点画面空白          (700,900)    无       ← 取消
8    无选中再点空白        (700,900)    无       ← 幂等
```

另有 7 组静态坐标判定复算（空白/源/边界/黑边）全部符合预期。

### 5.3 构建

- `cargo test --features live --bin firepush` → **49 passed / 0 failed**（专项 deselect 4 passed、人工点击序列 1 passed）
- `cargo build --release --features live` → Finished，零错误
- `target/release/firepush.exe` 已重建（2026-12-21 23:38:57，38.9MB），含本次修复

## 6. 边界与说明

- **不做**失焦取消 / 点界面其它区域取消：对齐 OBS，避免调音量、切窗口时误掉选中。
- 双击还原（Canvas 档）仍只由外层 handler 处理；取消选中与其互不干扰。
- FitWindow 档下点空白取消选中后，画面由"选中源特写"回退为"整幅 contain"——这是取消特写的预期结果，与 OBS 一致。
- 本机无 GUI 实机点击环境，逻辑与数值层面已用测试 + 模拟完整覆盖；最终手感建议跑起来点一下确认。
