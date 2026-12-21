# 预览区右键「缩放至窗口」失效 + 本地视频无画面 修复记录

> 记录时间：2026-12-21 20:30
> 状态：**已修复，自动化测试 38 passed / 0 failed，`cargo check` 零错误**
> 范围：`src/pcpush_ui/app.rs`

---

## 1. 问题 1：右键子菜单「缩放至预览框」不起作用

### 1.1 根因（回归定位）

git 历史：
- `54479ce feat(ui): add preview scaling modes` —— 加入「预览缩放」子菜单，FitWindow 档 = 整幅 contain。
- `ab43459 fix(ui): fit preview-to-window mode to active source instead of whole canvas` —— 把 FitWindow 改成「聚焦选中源 cover 放大铺满预览框」，这才是用户记忆中"起作用"的行为。
- **工作区未提交改动**把 `focus_transform` 删除，FitWindow 退回 `contain_geom(...,1.0,None,None)` —— 与默认档视觉完全一致，于是点「缩放至预览框」看起来毫无变化 = "不起作用"。

菜单 handler 本身是通的（点击 → `set_preview_scale_mode(FitWindow, cx)`），坏的是 FitWindow 档的几何语义被回退。

### 1.2 修复

1. 新增纯函数 `focus_geom(vw, vh, src)`（app.rs）：复刻 ab43459 的聚焦数学，输出与 `contain_geom` 同格式的 `(left, top, width, height)`，供画面/虚影/实色三层结构共用。
2. `preview_geom` 的 FitWindow 档优先用 `focus_geom(选中源矩形)`；无选中源时用全部可见源并集；源非法/无可见源时回退整幅 contain。
3. 菜单文案「缩放至预览框」→ **「缩放至窗口」**（用户要求恢复原名），枚举注释同步。
4. 坐标基准 `drag_coord_basis` 无需改：它取 `gw/1920` 作 scale，聚焦几何的 `gw=disp_w` 天然给出放大后的正确比例，与 ab43459 设计一致。

### 1.3 行为

| 档位 | 修复前 | 修复后 |
|---|---|---|
| 缩放至窗口（默认） | 整幅 contain（与默认无差别，点击"不起作用"） | 选中源 cover 放大铺满蓝框（源特写，短边贴框长边裁切） |
| 缩放至画布真实尺寸 | 1:1 像素 + 滚轮/平移 | 不变 |

无选中源时用全部可见源并集做特写；删空/全隐藏时回退整幅 contain。

---

## 2. 问题 2：预览本地视频没看见画面

### 2.1 根因

`source_preview_content()` 的 match 里只有 `SourceType::Camera | SourceType::Screen → 透明 div`（让底层合成图 `preview_canvas` 透出），**唯独漏了 `SourceType::Video`**，落到 `_ => placeholder(&s.name)` —— 画一个覆盖整块的占位盒，把合成图里的视频画面盖住。

视频解码链路本身正常：`ensure_inputs` 为 Video 源 spawn ffmpeg 解码线程 → 帧写入 `video_previews[id].video` → `composite_preview` 把它合成进 `preview_canvas`。问题只在最后一层"透传"漏了一个类型。

### 2.2 修复

新增纯函数 `preview_passthrough(t)`（`Camera | Screen | Video` 返回 true），`source_preview_content` 在 match 前先判断它：帧源一律返回透明 div 透传合成图。Image/Color/Text 等非帧源各画自己的内容。

---

## 3. 测试（自动化 + 模拟人工点击）

```
cargo test --bin firepush  →  test result: ok. 38 passed; 0 failed
cargo check                →  Finished `dev` profile
cargo build --bin firepush →  Finished `dev` profile
```

### 3.1 自动化测试（本次新增 5 项，p4_geometry_tests）

- `focus_geom_covers_full_source_in_viewport`：16:9 源 cover 后精确铺满视口。
- `focus_geom_cover_crops_long_edge`：竖屏源宽贴满、高居中裁切。
- `focus_geom_rejects_invalid_source`：零尺寸源 / 零视口回退 contain。
- `simulated_click_scale_to_window_changes_geometry`：模拟点击前后源尺寸显著变化（回归"不起作用"）。
- `local_video_source_passes_through_composite_canvas`：Video/Camera/Screen 全部透传（回归"无画面"）。

另有 2 项测试在第一次运行时失败——是测试断言写反了 cover 方向（竖屏源放进横屏视口应是"宽贴满、高裁切"而非相反），修正断言后通过，算法本身正确。

### 3.2 模拟人工点击测试（独立脚本数值核对，视口 1000×562.5）

| 源 | 点击前 (x,y,w,h) | 点击后 (x,y,w,h) | 放大 |
|---|---|---|---|
| 摄像头小窗 480×270 @ (480,270) | 250,141,250,141 | 0,0,1000,562 | 4.00x |
| 中央视频 640×360 @ (640,360) | 333,188,333,188 | 0,0,1000,562 | 3.00x |
| 全屏源 1920×1080 | 0,0,1000,562 | 0,0,1000,562 | 1.00x（已铺满） |
| 竖屏源 360×640 @ (780,220) | 406,115,188,333 | 0,-608,1000,1778 | 5.33x（高裁切） |

点击后源均显著放大并铺满视口 → "缩放至窗口"生效。

---

## 4. 构建 / 运行环境说明（已解决 ✅）

> 2026-12-21 晚更正：此前判断"本机无法编译 live"是**错误的**。SDK 一直在项目目录内，只是没有设成全局环境变量。

**本机 live 编译环境（已实测可用）**：

| 项 | 路径 |
|---|---|
| FFmpeg SDK（含 include/lib/pkgconfig） | `D:\work\weimiao\saas-live\firepush\tmp\sdk\ffmpeg-n8.1-latest-win64-gpl-shared-8.1` |
| libclang.dll（bindgen 用） | `D:\work\weimiao\saas-live\firepush\tmp\pylib\clang\native` |
| 运行时 DLL（PATH / exe 同目录） | `D:\work\weimiao\saas-live\firepush\FFmpeg` |

`ffmpeg-sys-next` 的 build.rs 查找顺序：`FFMPEG_DIR` 环境变量 → vcpkg → pkg-config。本机无 vcpkg/pkg-config，但 README 记录的 `FFMPEG_DIR` 方式有效。SDK 的 `.lib`（avcodec.lib 等）与 `include/` 齐全，BtbN n8.1 win64 gpl shared，与运行时 DLL（avcodec-62 等）版本一致。

**正确的构建命令**（PowerShell，注意 SDK 路径不要用 bash 反斜杠 export，会被吞）：

```powershell
$env:FFMPEG_DIR = "D:\work\weimiao\saas-live\firepush\tmp\sdk\ffmpeg-n8.1-latest-win64-gpl-shared-8.1"
$env:LIBCLANG_PATH = "D:\work\weimiao\saas-live\firepush\tmp\pylib\clang\native"
$env:PATH = "D:\work\weimiao\saas-live\firepush\FFmpeg;$env:PATH"
cargo test --features live --bin firepush
cargo build --release --features live
```

**实测结果（2026-12-21 22:53）**：
- `cargo check --features live`：Finished，零 error。
- `cargo test --features live --bin firepush`：**41 passed / 0 failed**；日志确认 [FFmpeg] Initialized (from PATH)、VideoFile 真实解码播放 `c.mp4` 168 帧 @24fps（probe_playback_pace 测试）。
- `cargo build --release --features live`：Finished，`target\release\firepush.exe` 38.9MB，LastWriteTime 22:53:12，PE 导入表含 avdevice/avfilter/avformat/avutil-62 系列（live 版确认）。
- 之前 `cargo test` 报 `STATUS_DLL_NOT_FOUND` / `STATUS_DLL_INIT_FAILED` 均因 bash 里用反斜杠 export PATH 导致路径被吞；改用 PowerShell 正确设置后通过。
- launcher 拉起**同目录**的 `firepush.exe`（launcher.rs:43），即 `target\release\firepush.exe`——本次已用含修复的 live 版覆盖，双击 `firepush-launcher.exe` 即为最新修复版。
