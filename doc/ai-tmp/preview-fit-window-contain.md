# 「缩放至窗口」改为 OBS 适配画布（A 方案）

## 需求与结论
按用户确认：`PreviewScaleMode::FitWindow`（右键 → 预览缩放 → 缩放至窗口）从「cover 放大选中单源铺满蓝框、裁掉长边」改为 **OBS「适配画布 / Fit to Screen」语义**：

- **预览几何**：整幅输出画布 contain 等比缩放进蓝框（16:9 画布正好贴满蓝框，无黑边、无裁切、无变形）。
- **菜单动作**：点「缩放至窗口」时，把选中源（无选中时取最上层可见帧源）按固有宽高比 contain 放大到铺满 **1920×1080 虚拟画布**，居中写回源矩形。16:9 视频 → 源铺满画布 = 铺满蓝框；非 16:9 视频 → 贴一边、另一轴留黑边，完整不裁切。
- 选中红框 / hover 蓝框贴合源在画布内的真实矩形，不会溢出蓝框，也不存在「铺满后无空白可点」的死角（点预览框外普通左键仍可退选中）。
- 右键菜单已收敛为**一级单入口**：右键预览框直接弹出唯一菜单项「缩放至预览窗口」（`PREVIEW_SCALE_MENU_LABEL`），点击执行 A 方案并关闭菜单；删除「预览缩放 ›」父项、二级子菜单及 `point_in_preview_submenu` 溢出排除。
- 历史 Canvas 档代码保留（滚轮缩放 / 中键平移 / 双击还原 100%、`preview_scale_mode` 持久化），仅删除菜单入口，兼容已有配置。

## 代码改动（`src/pcpush_ui/app.rs`）
- 删除 `focus_geom()`（cover 特写几何，不再使用）。
- 新增 `fit_window_geom(vw, vh, ow, oh) = contain_geom(vw, vh, ow, oh, 1.0, None, None)`；`preview_geom()` 的 `FitWindow` 分支直接返回它，不再依赖 `active_source_id` 或可见源并集。
- 新增 `fit_source_to_canvas_rect(aspect)`：按固有比例在 1920×1080 内取最大居中内接矩形（非法比例回退 16:9）。
- 新增 `fit_active_source_to_canvas(cx)`：选中源优先、否则取最上层可见帧源（Camera/Screen/Video），用 `source_aspect()` 锁固有比例，调用 `update_source_rect` 写回，再 `set_preview_scale_mode(FitWindow)`；菜单「缩放至窗口」handler 改调本方法。
- 预览框三层结构、拖拽坐标基准 `drag_coord_basis`、点空白取消选中、预览框外左键取消选中、菜单边界处理均保持不变。

## 测试
- `cargo test --features live --bin firepush`：**55 passed / 0 failed**。
  - 新增 `fit_source_to_canvas_fills_canvas_for_16_9`、`fit_source_to_canvas_letterboxes_for_non_16_9`；
  - 保留 `fit_window_geom_is_whole_canvas_contain`、`fit_window_geom_never_crops_any_source`、`fit_window_geom_letterboxes_centered_for_non_16_9_output`；
  - `simulated_click_scale_to_window_fits_source_to_canvas` 覆盖「点菜单 → 源适配画布 → 视频铺满蓝框 → 点预览框外退选中」；12 步预览框外左键取消选中状态机保留。
- 独立模拟人工点击 14 步 + 4 种源比例（16:9 / 9:16 / 21:9 / 4:3）几何复算：**ALL PASS**。
- `cargo build --release --features live`：Finished，`target\release\firepush.exe`（38,983,680 bytes，2026-12-22 00:58:01）。
