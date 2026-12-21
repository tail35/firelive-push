# 预览区对齐 OBS：可落地改造方案

> 记录时间：2026-12-20 ~ 12-21
> **方案已按可落地性重写（v2）**：GPU 合成 + 独立 D3D11 设备 + 预览侧读回；不再假设"GPUI 直接显示 GPU texture"（GPUI 0.3.0 不支持）。
> 优先级：**P4（纯 UI 对齐）先行** → P1/P2（GPU 合成，条件启用）→ P5（编码路径，按硬件探测决定）。
> 核查来源：本机 `gpui 0.3.0` crate 源码（`assets.rs` / `window.rs` / `scene.rs`）、libobs `obs-video.c` `obs-display.c`、firepush 现有代码。

## 0. 结论摘要

| 问题 | 结论（已修正为可落地） |
|---|---|
| 视频渲染方式 | GPU 合成走**独立 D3D11 设备**（自建 device，不依赖 GPUI 私有后端）；结果读回 CPU `RenderImage` 显示预览 |
| 预览侧零读回 | ❌ **落不了地**：GPUI 0.3.0 的 `RenderImage` 是 CPU BGRA buffer，`window.paint_image()` 只吃 CPU 字节，且不暴露 GPU device/texture 句柄。必须读回，预览 8fps 成本可控 |
| 多源图层 | 独立 D3D11 RT 上按 z-order 顺序绘制（ViewProj），不依赖 GPUI |
| 选中/标记层 | GPUI overlay div，**不进合成纹理、不进推流**（与 OBS 在 swapchain 上画 `DrawSceneEditing` 等价）——保持不动 |
| GPU 不可用 | 自动降级到现有 CPU 合成（`composite_preview`），推流不中断 |
| 推流侧 readback | 本机 nvenc/qsv/amf **全部不可用**，只能软件编码（x264）→ 仍走 CPU BGRA；异步 staging 作为可选优化 |
| 本机收益判断 | **当前机器做 GPU 合成不划算**（无硬件编码器 → 合成后必须读回，收益被抵消）；故 P4 先行，GPU 合成设为硬件可用时才启用 |

## 1. 为什么原方案落不了地（关键修正）

原方案假设"GPU 合成结果直接作为 GPUI 预览纹理，零读回"。核查 GPUI 0.3.0 源码后确认此路不通：

| 核查项 | 事实 | 后果 |
|---|---|---|
| `RenderImage`（`gpui/src/assets.rs:43`） | `data: SmallVec<[Frame;1]>`，`as_bytes()` 返回 CPU 字节切片，注释明确 "A cached and processed image, in BGRA format" | 预览图片必须是 CPU buffer |
| `window.paint_image()`（`window.rs:5917`） | 签名只接受 `Arc<RenderImage>` + `frame_index`；内部按 `RenderImageParams` 查 sprite atlas | 无法传入外部 GPU texture 句柄 |
| GPU 句柄暴露 | `gpui` crate 无 `pub fn device()` / Renderer trait；`platform/` 只有 `test`；Windows 渲染后端不在此 crate 公开 API 中 | 自绘 RT 无法注入 GPUI 渲染管线 |
| 编码可用性（本机实测） | nvenc `CUDA_ERROR_NO_DEVICE`、qsv 像素格式不支持、amf DLL 打不开 | 硬件编码零读回路径在本机无法启用 |

**结论**：必须自建图形设备，且预览侧接受一次读回。这仍然是"严格对齐 OBS 的合成模型"（一张 RT、顺序绘制、纹理帧消费），只是**消费侧**受 GPUI 限制而多一次读回——OBS 的预览窗口能零读回是因为它的 display 是原生窗口，而 GPUI 不是。

## 2. 现状机制（改造前基线）

### 2.1 两条独立链路

```
画面链路：视频源帧 → composite_preview(CPU 合成一张 BGRA) → 预览显示 img
                                                          └→ 推流/录制 publish（active 态，同一帧）
标记链路：源布局 x/y/w/h → GPUI overlay div(红框/手柄/导航线/标注) → 叠加到预览（不进合成/推流）
```

标记链路与画面链路完全独立——标记只画在预览编辑器里，永不进推流。这是 OBS 的核心设计，**改造后保持不变**。

### 2.2 视频渲染

`composite_preview()`（app.rs:357）：拿各可见源最新帧 → 在 `stream_out_w × stream_out_h` 的 BGRA buffer 上逆序 blit（`video_srcs.iter().rev()`）→ 1920×1080 虚拟坐标映射到输出分辨率 → 1:1 走 `copy_from_slice`，缩放走 LUT → `ImageBuffer::from_raw` → `RenderImage` 预览显示；active 态同一帧 `live_canvas.publish()` 喂推流/录制。一次合成、多方消费，但发生在 CPU。

### 2.3 多源图层与标记

预览里没有"多个图层"——所有源已拍平进那一张 BGRA 图。层概念只在两处：
- 合成阶段：`video_srcs.iter().rev()` 决定 z-order（index 大者在上）
- 标记阶段：`build_source_stack`（app.rs:2780）同样 `srcs.iter().rev()` + `relative()` 百分比定位

`source_preview_content()`（app.rs:2892）中 Camera/Screen 返回**空 div**（app.rs:2910-2912），画面靠背后合成图透出；Image/Color 源自己画。

标记三层结构（Picture 裁切 / Ghost 不裁切虚影+交互 / Solid 裁切实色）；红框 `border_1`、8 手柄 `10×10 border_2` 空心、4 条 `1px` 导航线从源中心到画布四边、4 个 `xxxpx` 标注。交互挂 Ghost 层，`cx.stop_propagation()` 保证重叠源只有顶层响应。

### 2.4 关键 API 事实（影响标记改造）

核查 GPUI 0.3.0 并对照现有踩坑记录：
- ✅ `Div::on_hover`（`div.rs:698`）**存在**——hover 蓝框可实现
- ✅ `Div::on_mouse_move`（`div.rs:302`）存在
- ❌ 原记录"GPUI 无 hover-enter/leave"已过时（那个结论针对旧 fork；官方 0.3.0 有 `on_hover`）——实现前先用一个最小 demo 验证再全量铺开
- ⚠️ `PcpushSource`（types.rs:122）**没有 rotation 字段**（只有 Transform 结构体有 `rotate`，但源未使用）→ **旋转手柄需先给源模型加 `rotation: f32` 并改持久化/合成，成本高，P4 阶段不做**

## 3. OBS 的实际机制（核对源码后）

libobs 有封装 D3D11 / OpenGL / Metal 的图形子系统（`gs_*`）。**一个 canvas 只有一个 `render_texture`**：

1. `tick_sources()` — 源帧上传纹理（异步源每源一张 `async_texture`，常驻；场景本身不占独立纹理，直接递归画进当前 RT）
2. `render_main_texture()` — 绑定 `render_texture` 为 RT，清屏，设 base canvas 正交投影 + 视口，`obs_view_render()` 按通道顺序调 `obs_source_video_render()`，所有源依次画进同一张 RT，x/y/缩放/旋转靠 ViewProj 矩阵
3. `render_output_texture()` — 必要时缩放到 `output_texture`
4. 编码 — 见 3.1
5. `render_displays()` — 主纹理 blit 到预览 swapchain；选中框/手柄/导航线由前端在主纹理之后画到 swapchain 上 → **天然不进推流**

关键：不是"每个源一张纹理叠加"——是**一张 RT 上顺序绘制**。

### 3.1 编码双路径

| 路径 | 编码器 | 做法 | 读回 |
|---|---|---|---|
| 硬件 | NVENC / QSV / AMF | `render_convert_texture` 转 NV12/P010 → `gs_texture_get_shared_handle` → 带 handle 的 `obs_tex_frame` 入队 → GPU 编码线程直接编码 | 零读回 |
| 软件 | x264 | `stage_output_texture` 经 `gs_stage_texture` 异步拷到 staging → 多缓冲轮换 → 独立 `video_thread` map 读回 → `video_output` 队列 | 必须读回，但不阻塞渲染线程 |

firepush 现状 = 强制软件编码路径，且连异步 staging 都没有。硬件编码零读回**依赖 GPU-first 的 output 接口**（`obs_tex_frame`），不是编码器碰巧支持。

## 4. 可落地改造方案

### 4.1 架构（修正版）

```rust
// 独立图形设备：自建 D3D11 device，完全不依赖 GPUI 私有后端
struct D3d11Compositor {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    rt: ID3D11Texture2D,          // 合成 RT = stream_out_w × stream_out_h
    shader: (ID3D11VertexShader, ID3D11PixelShader), // 画四边形 + 采样源纹理
    src_textures: HashMap<SourceId, ID3D11Texture2D>, // 每源一张动态纹理（上传帧）
    readback_tex: ID3D11Texture2D, // staging，供预览/软件编码读回
}

trait VideoCompositor {
    fn composite(&mut self, scene: &Scene, frames: &FrameSet) -> CompositedFrame;
}

struct CompositedFrame {
    bgra: Arc<Vec<u8>>,  // 预览（8fps）+ 软件编码 + live_canvas.publish 共用
    // 硬件编码启用时额外产出共享纹理句柄（P5b，本机暂不启用）
    texture_handle: Option<SharedTextureHandle>,
}
```

消费分工：
- **预览**：`bgra` → `RenderImage::new` → GPUI `img()`（读回一次，8fps 成本可控）
- **软件编码（本机）**：`bgra` → `live_canvas.publish()` → 现有链路不变
- **硬件编码（未来机器）**：`texture_handle` → 编码器共享纹理 → 零读回
- **降级**：D3D11 device 创建/shader 编译/RT 分配失败 → 切 `CpuCompositor`（现有 `composite_preview`）

### 4.2 分阶段实施（按优先级）

| 阶段 | 内容 | 依赖 | 风险 | 本机收益 |
|---|---|---|---|---|
| **P4（先做）** | 视口几何 contain 铺满消除黑矩形 + 标记 OBS 化（恒定像素实线、实心手柄、四边中点导航线、hover 蓝框） | 无 | 低 | ✅ 立即见效，达成用户最初目标 |
| P1 | 抽 `VideoCompositor` trait，把现有 CPU 合成封装进去，行为零变化 | 无 | 低 | 无（纯重构） |
| P2 | 独立 D3D11 合成器：源帧上传 → shader 绘制 → RT → staging 读回 `bgra` | P1 | 中 | ⚠️ 无硬件编码器时收益 ≈ 0 甚至负，需 benchmark 决定是否启用 |
| P3 | 降级探测 + device lost 处理 + 无缝切换 + 日志/UI 角标 | P2 | 中 | 保障稳定性 |
| P5a（可选） | 软件编码异步 staging（多缓冲轮换 + 独立线程 map） | P2 + 实测瓶颈 | 中 | 减少编码阻塞 |
| P5b（可选） | 硬件编码检测 + 共享纹理句柄入队，零读回 | P2 + 有硬件编码器的机器 | 高 | ✅ 仅在有独显机器兑现 |

**执行原则**：P4 先做完并 UI 自测；P2 上线前必须跑 benchmark（`composite_preview` CPU 耗时 vs D3D11 合成 + 读回耗时），本机若无收益则 P2/P3 只做代码不默认启用（配置开关），等部署到有硬件编码器机器再打开。

### 4.3 降级策略（回答"GPU 不支持怎么办"）

**答案：会降级，自动。** 双后端，D3D11 优先、CPU 兜底。

| 条件 | 处理 |
|---|---|
| 启动时 D3D11 device 创建失败 | 选 CPU 后端，`warn` 日志 |
| shader 编译 / RT / staging 分配失败 | 同上 |
| 运行时 device lost（TDR、驱动重置、休眠唤醒） | 自动切 CPU，日志 + UI 状态角标 |
| 软件渲染器（WARP）性能不足 | 性能探测后切 CPU |

无缝切换：两后端都产出统一 `CompositedFrame`（`bgra` 必备），`live_canvas` 是唯一消费点，切换只换生产者，推流/录制无感；切换瞬间保留上一帧缓存。不从 CPU 自动升回 GPU（device lost 后状态不稳，防抖）；重启或手动重试才升级。

必须保留 CPU 后端的原因：① 直播稳定性优先，不能因 GPU 失败停播；② 现有 CPU 合成已验证（PTS 修复、静态帧 publish 门控、8fps 节流）；③ 目标机器硬件不确定（HD4600 集显 / 远程桌面 / 虚拟机 / 可能迁 Linux）；④ OBS 桌面端遇图形初始化失败是报错退出，服务端场景必须有 fallback。

### 4.4 P4 具体改动（可立即编码）

| 元素 | 当前 | 改造后 | 实现要点 |
|---|---|---|---|
| 视口几何 | 合成图按 output 尺寸居中 → 黑矩形 | contain 铺满视口 | OBS `GetScaleAndCenterPos`：`scale = min(vp_w/canvas_w, vp_h/canvas_h)`，居中；合成图 `w_full h_full` 铺满 |
| 红框 | `border_1` 随缩放变粗 | 恒定 2 设备像素 | `px(2.0 / devicePixelRatio)` 或用绝对像素 div 手绘四边；先 demo 验证 DPR 行为 |
| 8 手柄 | 空心 `border_2` 10×10 | 红色实心方块 | `bg(red)` + `w(px(8.0)).h(px(8.0))`，去掉 border |
| 旋转手柄 | 无 | P4 不做 | 源模型无 rotation 字段，需改 types.rs + 持久化 + 合成，另立专项 |
| 导航线 | 从源中心十字到四边 | 从源四边中点画到画布边界 | 4 条线起点改 `(cx, top)/(cx, bottom)/(left, cy)/(right, cy)` |
| hover 框 | 无 | 加蓝色 hover 框（无手柄） | 用 0.3.0 的 `Div::on_hover` + 状态字段；先 demo 验证 |
| 标记层不进推流 | ✅ 已经是 | 不变 | 保持三层结构 |

### 4.5 P2 落地细节（D3D11 独立设备）

1. 新建 `src/compositor/d3d11.rs`（或 `src/pcpush_ui/compositor.rs`），依赖 `windows` crate（`windows-core` 已在 `live` feature 中）
2. device 创建用 `D3D11CreateDevice`，flags 允许 `D3D11_CREATE_DEVICE_BGRA_SUPPORT`；失败即返回 `Err` → CPU 后端
3. 每源 `ID3D11Texture2D`（`USAGE_DYNAMIC` + `CPU_ACCESS_WRITE`），帧到达时 `Map`/`memcpy`/`Unmap`
4. RT 用 `D3D11_USAGE_DEFAULT` + `RENDER_TARGET`，shader resource view 供采样
5. 每帧：清屏 → 对每个源设 ViewProj 常量缓冲 → `Draw` 四边形 → `CopyResource` 到 staging → `Map` 读回 BGRA
6. 读回的 BGRA 交 `RenderImage::new` + GPUI `img()`（沿用现有 `drop_image` 防泄漏逻辑，见 preview_view.rs:88/97）
7. benchmark：`Instant::now()` 包住合成+读回，日志输出 `compose: cpu=Xms gpu=Yms`，连续 100 帧取均值

## 5. 改动对照（最终）

| 元素 | 当前 | 最终 |
|---|---|---|
| 视频渲染 | CPU 逐像素合成 | D3D11 RT 合成（无硬件编码器时不默认启用）；降级回 CPU |
| 多源定位 | 整数坐标 + LUT | ViewProj 矩阵，源纹理顺序绘制 |
| 预览显示 | CPU `RenderImage` | 仍 CPU `RenderImage`（GPUI 限制，一次读回，8fps） |
| 视口几何 | 合成图按 output 尺寸居中 → 黑矩形 | contain 铺满视口，消除黑矩形 |
| 红框 | `border_1` 随缩放变粗 | 恒定 2 设备像素实线 |
| 8 手柄 | 空心 `border_2` 10×10 | 红色实心方块 |
| 旋转手柄 | 无 | 不做（源无 rotation 字段，另立专项） |
| 导航线 | 从源中心十字到四边 | 从源四边中点画到画布边界 |
| hover 框 | 无 | 蓝色 hover 框（on_hover，需 demo 验证） |
| 标记层不进推流 | ✅ 已经是 | 不变 |

## 6. 验收标准

- **P4**：UI 截图确认黑矩形消失、画面铺满视口；选中框/实心手柄/四边中点导航线/hover 框正确；标记不进推流（录制回放画面无标记）；拖拽坐标不错位；两档切换正常
- **P1**：重构前后输出帧逐字节一致（可加测试对比 BGRA buffer）；`cargo check` + release build 零错误
- **P2**：benchmark 日志完整；D3D11 路径与 CPU 路径输出画面视觉一致；`drop_image` 计数平衡（CREATED == DROPPED + 1）
- **P3**：强制 device lost 模拟（或注入失败）后自动切 CPU，推流不中断
- **P5a/P5b**：按实测与硬件探测结果决定是否启动

**结论**：本方案所有环节均映射到现有可验证的 API/代码路径，无"GPUI 直接显示 GPU texture"这类不可落地假设。P4 可立即开工；GPU 合成作为条件性优化，不承诺在本机有收益。
