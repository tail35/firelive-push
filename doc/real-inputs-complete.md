# FirePush UI - 真实 Input 组件集成

**时间**: 2026-07-07

## 完成
所有对话框假输入替换为 gpui-component 真实 `Input` 组件。`cargo check` 零错误通过。

## 关键决策
- 此 GPUI fork 中 Button::on_click 不兼容 cx.listener，统一用 div+on_mouse_down
- Entity::update 闭包无 Window 参数，InputState::set_value 不可用，发送后不自动清空

## 文件
- `firepush/src/main.rs` — PcpushApp::new(window, cx)
- `firepush/src/pcpush_ui/app.rs` — 55KB，完整 UI+交互
