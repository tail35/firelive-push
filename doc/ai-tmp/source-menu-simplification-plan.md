# firepush「添加源」菜单收敛改造计划

> 记录时间：2026-12-23 10:05
> 产品定位：**教育 / 电商 / 带货直播**
> 基线提交：`6403284`（`fix(dshow): 关闭 FilterGraph 参考时钟，修复 NullRenderer 导致的摄像头首帧冻结`）
> 设计图：[source-menu-simplification-design.svg](source-menu-simplification-design.svg)
> 状态：**已按本计划实施完成（2026-12-23）**，并遵守原有 `theme.rs` 深浅色主题包装与实时预览/保存/取消回滚机制

---

## 1. 结论先行

当前「添加源」菜单的 13 项是按「全功能 OBS」照搬的，与教育/电商/带货定位不匹配，而且**实现严重虚高**：

- **真正进入推流画布的只有 3 项**：摄像头、屏幕采集、本地视频。
- **本地图片、色源只在 UI 层绘制，不进 `live_canvas`** → 推流和录制里看不到。
- **其余 8 项是占位符或重复入口**：点开只显示源名称文本；菜单里的「麦克风 / 系统声音」也不参与真实音频混音。

收敛目标：

| 动作 | 数量 | 项目 |
|---|---|---|
| **保留（已可用）** | 3 | 摄像头、屏幕采集、本地视频 |
| **做实（P0）** | 2 | 本地图片（补进合成图）、文本（价格牌/优惠贴片） |
| **做实（P1）** | 1 | 窗口采集（单窗口共享） |
| **从菜单移除（归回混音器）** | 2 | 麦克风、系统声音 |
| **砍掉** | 5 | 游戏采集、浏览器源、色源、嵌套场景、AI 数字人 |

改造后菜单只剩 **6 个画面源**，全部能真实进入推流画布；音频统一由混音器全局通道管理。

---

## 2. 现状盘点（代码级证据）

入口：`src/pcpush_ui/app.rs`

| 代码位置 | 事实 |
|---|---|
| `SRC_MENU_VISUAL` / `SRC_MENU_AUDIO` / `SRC_MENU_COMBO`（`:3170-3188`） | 共 13 个菜单项，分三组 |
| `preview_passthrough()`（`:3022`） | 仅 `Camera \| Screen \| Video` 返回 true |
| `composite_preview()`（`:368-474`） | `video_srcs` 只收 Camera / Screen / Video；`ComposeSource` 只吃 `VideoFrame`；`live_canvas.publish()` 只发布这张合成图 |
| `source_preview_content()`（`:3026-3049`） | `Image` 用 `gpui::img()`、`Color` 用 `bg()` 画在 UI 层；其余 `_ => placeholder(&s.name)` |
| `add_source_of_type()`（`:2252`） | 13 项走同一创建逻辑，仅给 Camera/Image/Video/Mic/SystemAudio 初始化 `config`，其他为 `Null` |
| `poll_audio()`（`:1714`） | 场景音频源只创建电平监控与音量滑块；推流引擎 `src/streaming/mod.rs`、`recorder_engine.rs` 只消费 `config.microphone_device` + `DesktopAudioCapture`，**不读场景音频源** |
| `src/pcpush_ui/source_props.rs:359` | 属性对话框只针对 Camera / Image / Screen / Video 有真实分组，其余落到 `{:?}` |

**结论**：菜单的「可选数量」与「可交付能力」严重脱节，主播点 10 次有 10 次得不到有效画面/声音，属于产品可信度问题，不只是精简 UI 的问题。

---

## 3. 逐项取舍矩阵

### 3.1 保留（已实现，业务刚需）

| 源 | 业务理由 | 现状 |
|---|---|---|
| 摄像头 | 讲师 / 真人出镜 / 带货主播 | MF + DirectShow 双后端，OBS Virtual Camera 可用；属性控制完整 |
| 屏幕采集 | PPT 课件、商品页、订单/库存后台演示 | `windows-capture` 真实采集 |
| 本地视频 | 片头、课程录播、商品宣传片循环 | ffmpeg 解码线程 + 音频队列，真实进合成图 |

### 3.2 做实（保留菜单项，补齐真实进流能力）

| 源 | 业务理由 | 当前缺口 | 优先级 |
|---|---|---|---|
| 本地图片 | 商品主图、Logo、二维码、促销贴片——带货高频 | 仅 UI 层 `gpui::img`，不进 `live_canvas`；`ImageProps` 已定义 `fit/radius/border/blend/flip` 但未在合成链路生效 | **P0** |
| 文本 | 价格牌、优惠信息、课程标题、开播公告——转化链路关键 | 纯占位符，无 `TextProps`、无渲染 | **P0** |
| 窗口采集 | 只共享单个课件窗口 / 客服后台，避免暴露整个桌面 | 纯占位符 | **P1** |

### 3.3 从「添加源」菜单移除，但功能本身保留

| 源 | 处理 | 理由 |
|---|---|---|
| 麦克风 | 从菜单移除，保留混音器全局 `gmic` 通道 | 全局通道才是真实音频路径；菜单项创建了既不入推流、又与全局通道重名的「假源」 |
| 系统声音 | 从菜单移除，保留混音器全局 `gsys` 通道 | 同上 |

### 3.4 直接砍掉

| 源 | 理由 |
|---|---|
| 游戏采集 | 与教育/电商/带货零交集；还需游戏钩子 / DXGI 特殊路径，ROI 最低 |
| 浏览器源 | 完整实现 = WebView2 离屏渲染 + 进合成图，复杂度与 GPU/透明/DComp 坑极高；需要展示网页时用「窗口采集」抓独立 Edge 窗口替代 |
| 色源 | 纯色背景在这类直播里几乎无用；绿幕靠摄像头 + 滤镜，底色由画布/背景图解决 |
| 嵌套场景 | 多机位递归编排，带来尺寸映射/递归合成/音频路由复杂度；单场景多源直接摆位已够用 |
| AI 数字人（作为源） | 战略级独立产品线（模型、驱动、口型同步、算力、合规），不是加一个 `SourceType` 能解决的。若未来上线，正确接法是**数字人服务输出虚拟摄像头**，由现有「摄像头」源直接消费，零改造接入 |

---

## 4. 目标信息架构

完整视觉对比与链路设计见 **[source-menu-simplification-design.svg](source-menu-simplification-design.svg)**。

```text
画面来源
  摄像头          （核心，已可用）
  屏幕采集        （核心，已可用）
  窗口采集        （P1 做实）
  本地视频        （核心，已可用）
  本地图片        （P0 补进合成图）
  文本            （P0 做实）

音频：不在添加源菜单，统一由底部混音器全局通道管理（麦克风 / 系统声音常驻）
组合 / AI：整组移除
```

---

## 5. 分阶段实施计划

### P0-1：菜单收敛（最小风险，先落地）

**文件**：`src/pcpush_ui/app.rs`

- `SRC_MENU_VISUAL` 收敛为 6 项：`Camera / Screen / Window / Video / Image / Text`。
- 删除 `SRC_MENU_AUDIO`、`SRC_MENU_COMBO` 两组常量及对应菜单分组渲染。
- `menu_section()` 由 3 组减为 1 组（「画面来源」），或保留分组结构以便后续扩展，仅渲染一个分组。
- `add_source_of_type()` 中 `Mic / SystemAudio` 分支保留兼容（旧配置反序列化），但不再有菜单入口。

**兼容策略（重要）**：
- **不删除 `SourceType` 枚举变体**，避免历史 `scenes.json` 反序列化失败。
- 旧场景里若残留 `Game / Browser / Color / Scene / AiAvatar / Mic / SystemAudio` 源：加载时保留数据不崩溃，在源面板/预览中显示「该源类型已下线」灰色提示，并允许删除；不新增创建入口。这样老用户升级不炸、新用户看不到噪音。

### P0-2：本地图片进合成图

**文件**：`src/pcpush_ui/types.rs`、`src/pcpush_ui/app.rs`、`src/pcpush_ui/source_props.rs`、新增 `src/streaming/image_source.rs`（或放在 `capture.rs` 中）

**目标**：`Image` 从 UI 层 `gpui::img` 迁移到统一 BGRA `VideoFrame` 管线，与 Camera/Screen/Video 一样进 `composite_preview()` 的 `video_srcs` → `live_canvas`。

**实现要点**：
1. 复用项目已有 `image = "0.25"` 依赖，按 `ImageProps.path` 解码为 RGBA8 → 转 BGRA 紧密缓冲（项目合成约定为 BGRA/RGBA 字节序一致，跟随现有 `VideoFrame`）。
2. 新增缓存实体 `ImagePreview { path, width, height, latest: Arc<Mutex<Option<Arc<VideoFrame>>>>, updated: Arc<AtomicBool>, stop: Arc<AtomicBool> }`，与 `CamPreview / ScreenPreview` 同构；**静态图只在 `path` 变化时解码一次**，避免每帧解码。
3. `poll_sources()` 收集当前场景 `SourceType::Image` 的 `(id, path)`，新增/回收 `ImagePreview`，并把其 `latest_arc()/updated_arc()` 纳入 `composite_preview()` 的 `video_srcs`。
4. `preview_passthrough()` 加入 `SourceType::Image`，`source_preview_content()` 移除 `gpui::img` 分支 → 统一透明透传，选中红框/缩放手柄由 `build_source_stack` 叠加不受影响。
5. `fit` 适配（fit / fill / stretch / original）与 `flip_h / flip_v` 在解码后按目标 `PcpushSource.width/height` 做一次像素变换（仅在文件/尺寸/fit 变化时计算）；`radius / border_w / blend` 若本阶段不做，在属性对话框隐藏或标注「即将支持」，避免虚假开关。
6. 文件缺失/格式错误：写 `log::warn!` 并给占位灰帧，不阻塞主线程。

**验收**：添加图片源 → 预览可见 → 开播/录制 → 用 ffmpeg 抽一帧确认图片出现在输出视频中。

### P0-3：文本源做实

**文件**：`src/pcpush_ui/types.rs`、`src/pcpush_ui/app.rs`、`src/pcpush_ui/source_props.rs`、新增 `src/streaming/text_source.rs`

**数据结构**：新增 `TextProps`（`#[serde(default)]`）：

```rust
pub struct TextProps {
    pub text: String,           // 支持换行
    pub font_family: String,    // 默认 "Microsoft YaHei"
    pub font_size: u32,         // 默认 48
    pub color: String,          // 默认 "#FFFFFF"
    pub bg_color: String,       // 默认 "#00000000"（透明）
    pub bold: bool,             // 价格/优惠强调
    pub align: String,          // left / center / right
}
```

**实现要点**：
1. 利用项目 `windows` crate 已启用的 `Win32_Graphics_GdiPlus` feature，用 GDI+ 在内存位图渲染文字（含中文字体、换行、抗锯齿）→ 输出 BGRA `VideoFrame`，或退化为 `image` crate 内置位图字体（仅 ASCII，不推荐）。
2. 与 `ImagePreview` 共用同一套「静态帧缓存 + updated 标志」机制：仅在 `text / font_size / color / bg_color / bold / align / 源宽高` 变化时重绘一次，零常态 CPU。
3. `preview_passthrough()` 加入 `SourceType::Text`；`composite_preview()` 的 `video_srcs` 纳入文本源。
4. `SourcePropsWindow` 为 `Text` 增加编辑面板：多行文本输入、字号、颜色、背景色、加粗、对齐（复用现有 `Input` / `Slider` 组件风格）。
5. 绑定典型带货场景：默认文本「限时优惠 ¥99」，添加到画布后直接可见可播。

**验收**：添加文本源 → 输入中文价格 → 预览与推流输出均出现清晰文字 → 修改文本实时刷新。

### P1：窗口采集做实（可选排期）

**文件**：`src/streaming/capture.rs`、`src/pcpush_ui/app.rs`、`src/pcpush_ui/source_props.rs`

- `windows-capture` 2.x 支持窗口采集（按 `HWND` 而非显示器），新增 `WindowCapture` 实体，与 `ScreenPreview` 同构。
- 属性对话框提供窗口列表（枚举可见顶层窗口，显示标题 + 进程名）+ 缩略图/选中预览。
- 复用 `composite_preview()` 的 `video_srcs`，无需改合成器。
- 注意：采集自身窗口会形成递归反馈，枚举时应过滤 firepush 自身 HWND。

### P2（明确不做 / 远期）

- 游戏采集、色源、嵌套场景、浏览器源、菜单里的音频源：不做。
- AI 数字人：不作为 SourceType 实现；未来以独立服务输出虚拟摄像头，走「摄像头」源接入。

---

## 6. 代码改动总览

| 文件 | 改动 |
|---|---|
| `src/pcpush_ui/app.rs` | 菜单收敛为 6 项；`preview_passthrough()` 加入 `Image/Text`；`composite_preview()` 纳入静态帧源；`poll_sources()` 管理 `ImagePreview/TextPreview` 生命周期；旧类型源显示「已下线」提示 |
| `src/pcpush_ui/types.rs` | 新增 `TextProps`；`SourceType` 保留全部变体以兼容历史配置 |
| `src/pcpush_ui/source_props.rs` | 新增 `Text` 属性分组；`Image` 属性分组对齐实际生效项 |
| `src/streaming/image_source.rs`（新增） | 图片解码 + fit/flip 变换 + BGRA `VideoFrame` 缓存 |
| `src/streaming/text_source.rs`（新增） | GDI+ 文本渲染 + BGRA `VideoFrame` 缓存 |
| `doc/ai-tmp/source-menu-simplification-design.svg` | 设计图（已产出） |

---

## 7. 测试与验收标准

### 自动化测试
- `cargo test --features live --bin firepush` 全量通过（当前基线 67 passed）。
- 新增单测：
  - `src_menu_only_contains_supported_sources`：断言菜单仅 6 项且不含被砍类型。
  - `legacy_source_types_deserialize_without_panic`：旧 `scenes.json` 含 `Game/Browser/Color/Scene/AiAvatar` 仍能反序列化。
  - `image_source_decode_and_fit`：解码 PNG/JPEG → BGRA 尺寸与内容校验；fit/fill/stretch 输出尺寸正确。
  - `text_source_renders_cjk`：中文文本渲染非空且尺寸正确。
  - `static_frame_source_caches`：相同内容重复 grab 不重复解码/重绘。

### 模拟人工点击矩阵
1. 点「+」→ 菜单仅 6 项，无麦克风/系统声音/游戏/浏览器/色源/嵌套场景/AI 数字人。
2. 添加「本地图片」→ 选文件 → 预览可见 → 开播 → 抽帧确认输出含图片。
3. 添加「文本」→ 输入中文价格 → 预览与输出可见 → 改文字实时刷新。
4. 右键图片/文本源 → 设置 → 属性面板生效；「缩放至预览窗口」对选中源正常。
5. 混音器全局麦克风/系统声音电平正常，不因菜单移除受影响。
6. 加载含旧类型源的 `scenes.json` → 不崩溃、显示已下线提示、可删除。

### 实机验证
- `cargo build --release --features live` 通过。
- 真实开播 / 录制，用 ffmpeg 抽帧确认图片与文本进入最终输出，而非只存在于预览 UI。

---

## 8. 风险与边界

| 风险 | 应对 |
|---|---|
| 历史 `scenes.json` 含已砍类型 | 保留 `SourceType` 变体 + 降级显示，不删枚举、不做破坏性迁移 |
| 图片/文本进合成图后 CPU 上升 | 静态帧缓存，仅在内容/尺寸/样式变化时重绘一次；常态只做 Arc 克隆 |
| 中文文本渲染依赖系统字体 | 使用 Windows 自带 GDI+ + Microsoft YaHei；字体缺失时回退默认字体并记录日志 |
| 图片与摄像头叠加顺序 | 合成器按 `scene.sources` 顺序绘制，沿用现有 z-order 规则，不改合成器语义 |
| 用户未来确实需要浏览器源 | 用「窗口采集」抓独立 Edge 窗口替代；不为此提前引入 WebView2 离屏复杂度 |

---

## 9. 设计图

![firepush 添加源菜单收敛设计](source-menu-simplification-design.svg)

图中包含：改造前 13 项状态标注、改造后 6 项目标菜单、画面合成链路与音频链路对照。

---

## 10. 实施结果（2026-12-23）

- **P0-1**：菜单收敛为 6 项画面源；`SourceType` 全部变体保留，`is_menu_supported()` / `is_retired()` 区分，旧类型源在源面板显示「已下线」并可删除，右键菜单不提供「设置」。
- **P0-2**：新增 `src/streaming/image_source.rs`（`image` crate 解码 → BGRA 静态 `VideoFrame`，支持 fit/fill/stretch/original 与 flip_h/flip_v）；`StaticFramePreview` 统一缓存，纳入 `preview_passthrough()` / `composite_preview()` / `poll_sources()`；属性面板图片分组对齐实际生效项。
- **P0-3**：新增 `src/streaming/text_source.rs`（Win32 GDI `CreateDIBSection` + `DrawTextW` 渲染中文 → BGRA `TextProps` 静态帧，默认「限时优惠 ¥99」/ 32px / Microsoft YaHei）；`SourcePropsWindow` 增加多行文本、字号、颜色、背景色、加粗、对齐编辑。
- **P1**：`windows-capture` 2.x 按 `Window::from_name` 实现 `ScreenCapture::for_window` + `list_capture_windows()`（过滤自身窗口防递归反馈），属性面板提供窗口下拉。
- **主题合规**：所有新增/修改 UI 颜色均沿用 `app.rs` 主题常量与 `theme.rs` 的 `rgb/rgba` 包装，无硬编码主题色；浅色/深色实时预览、保存落盘、取消回滚机制回归通过。
- **验证**：`cargo test --features live --bin firepush` 连续 3 次 **73 passed / 0 failed / 1 ignored**（含计划要求的 5 项新单测）；`cargo build --release --features live` 通过；真实 UI 点击验证 6 项菜单、图片与文本进合成预览、文本属性改字号生效、主题切换与回滚。
- **并发修复**：为两个真实 DirectShow 设备测试加 `DS_DEVICE_TEST_LOCK` 串行锁，避免并行打开同一 OBS 虚拟摄像头触发 COM/FilterGraph 争用导致 `STATUS_ACCESS_VIOLATION`。
