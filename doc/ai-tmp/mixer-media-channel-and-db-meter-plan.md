# firepush 混音器：媒体源音频通道 + dB 电平展示改造计划

> 对应设计图：`doc/ai-tmp/mixer-audio-channel-design.svg`
> 目标：对齐 OBS 的两项能力（添加带声音的媒体源时混音器自动生成音频通道；音频通道有 dB 栏展示音频在动），但**展示形态按 firepush 自身窄面板重新设计**，不照搬 OBS 竖向 dB 柱。
> 状态：**计划，未改代码**。

---

## 1. 目标与范围

| 编号 | 目标 | 验收口径 |
|---|---|---|
| G1 | 添加**带音轨**的本地视频源后，混音器自动出现一条与源同名的音频通道（带「媒体」徽标） | 未推流时通道存在；删除源/切换场景后通道同步消失/切换；无音轨视频不生成通道 |
| G2 | 通道电平升级为「实时 dB 读数 + 0~-60 dB 刻度 + L/R 双声道绿/黄/红阈值条 + 白色峰值保持线」 | 有声时读数与柱实时起伏；静音显示 `-∞`、柱归零；接近 0 dB 出现黄/红提示 |
| G3 | 媒体通道的静音与音量滑块真正参与推流/录制混音 | 滑块/静音写回源配置并同步 `AudioGainState.per_source[源 id]`，引擎 MixerBus 实时生效 |
| G4 | 零破坏既有规范 | 主题令牌、`preview_theme`/保存/取消回滚、左右 8px 对称边距、`ScrollbarMode::Always`、独立实体自驱刷新（空闲 0 重绘）全部保持 |

**明确不做**：不改成 OBS 竖向通道条；不新增设置项；不改源/场景面板；不改主题切换机制与滚动条策略。

---

## 2. 现状代码证据（改造前）

1. **通道筛选只认设备通道** — `src/streaming/audio_level.rs:326` `kind_of_source_type()` 仅对 `Mic` / `SystemAudio` 返回 `Some`；`mixer_panel()`（`app.rs:3672`）与 `poll_audio()`（`app.rs:1935`）都依赖它，故 `SourceType::Video` 永远不进混音器、不建滑块与电平实体。
2. **媒体源音频数据其实已经存在** — `src/streaming/video_file.rs` 解码线程已把交错 f32 PCM 推入 `SharedAudio`（`AUDIO_QUEUE_CAP = 256`），`VideoAudioGrabber` 供推流引擎 MixerBus 使用；`VideoFileHandle` 已暴露 `audio_rate` / `audio_channels`（无音轨时为 0），且 `video_previews` 的 key 就是**源 id `s.id`**（`app.rs:1917`）。
3. **推流混音增益链路已就绪，但 key 不匹配** — `MixerBus::mix_once()` 按 `AudioGrabber::source_id()` 查 `AudioGainState.per_source`；而 `build_stream_config()`（`app.rs:1534`）与 `build_record_config()`（`app.rs:1697`）把 id 写成了 `format!("video-{}", h.path)`，与 UI 侧 `s.id` 对不上 → 媒体源目前无法用 UI 滑块/静音控制。
4. **电平数据模型是单声道聚合** — `AudioLevel` 只有 `rms_db / peak_db / peak_hold_db`（`-60..0 dBFS`，`norm()` 已实现）；WASAPI 采集（`audio_level.rs:150-205`）与视频解码（`video_file.rs:315-350`）拿到的都是交错 f32 PCM，具备拆 L/R 的条件。
5. **展示组件是横向 10px 细条** — `src/pcpush_ui/audio_meter.rs` `AudioMeterView` + `draw_meter()`：单填充条按峰值整条变色 + 白色峰值保持线，无刻度、无 dB 数字、无 L/R 区分。刷新为 160ms 定时器 + 20 段量化 + 2 段迟滞，仅 `cx.notify()` 自身，空闲 0 重绘。
6. **主题令牌** — `app.rs:794-812` 已有 `BG_PRIMARY / BG_SUCCESS / BG_WARNING / BG_DANGER / TEXT_MUTED`，经 `theme::rgb()` 包装后自动随深浅色映射。

---

## 3. 详细设计

### 3.1 通道来源与生命周期

在 `mixer_panel()` 与 `poll_audio()` 中共用同一个通道汇总函数 `collect_mixer_channels()`（新增，避免两处口径漂移），返回 `(id, name, source_type, muted, is_global, is_media)`：

- 全局 `app.audio_channels` → `is_global = true, is_media = false`（现有逻辑不变）。
- 当前场景中 `kind_of_source_type(s.source_type).is_some()` → 设备型音频源（现有逻辑不变）。
- 当前场景中 `s.source_type == SourceType::Video` 且 `#[cfg(feature = "live")] self.video_previews.get(&s.id).is_some_and(|h| h.audio_rate > 0 && h.audio_channels > 0)` → **媒体通道**，`is_media = true`，名称取 `s.name`，静音/音量取 `VideoProps`。

`poll_audio()` 的 `live` 集合纳入媒体通道 id，复用现有 `audio_sliders` / `audio_meter_views` 的创建与 `retain` 回收；删除源或切场景自动回收实体与后台任务。

### 3.2 电平采样：设备通道与媒体通道统一句柄

- `AudioLevel` 扩展双声道字段（保留原聚合字段兼容现有测试与外部调用）：
  ```rust
  pub struct AudioLevel {
      pub rms_db: f32, pub peak_db: f32, pub peak_hold_db: f32,   // 聚合 = max(L, R)
      pub left: ChannelLevel,                                     // rms_db / peak_db / peak_hold_db
      pub right: ChannelLevel,
  }
  ```
  新增 `AudioLevel::flush_lr(shared, sum_sq_lr, peak_lr, count_lr)` 纯函数：30ms 节流、按 `20*log10` 转 dB、静音底 `-60.0`、峰值保持每次回落 `0.4 dB`（与现逻辑一致），聚合取 L/R 最大值。
- **WASAPI 采集**（`audio_level.rs` `capture_loop`）：交错缓冲按 `channels` 拆 L/R（`channels >= 2` 时索引 `0=L, 1=R, 2=L...`；单声道 `L=R`），分别累计 `sum_sq` / `peak` / `count`，调 `flush_lr`。
- **视频解码**（`video_file.rs`）：`VideoFileHandle` 增加 `pub audio_level: Arc<Mutex<AudioLevel>>`（`spawn_video_file` 创建并随句柄返回）；解码线程在 `samples` 非空时、**push 队列之前**调用 `AudioLevel::flush_lr` 更新电平（按 `audio_channels` 拆 L/R，30ms 节流）。
  - 关键点：在入队前计算，因此**未推流时即使队列触顶丢弃旧帧，dB 条依然实时跳动**，与设备通道「推流前可自检」行为一致。
  - 无音轨时 `audio_rate == 0`，电平恒为 `-60 dB`，UI 不生成通道。
- `AudioMonitor` 新增 `pub fn from_shared(shared: Arc<Mutex<AudioLevel>>) -> Self`（`stop` 用默认 `AtomicBool`，`_thread = None`），使 `audio_monitors: HashMap<String, AudioMonitor>` 无需改类型即可同时承载 WASAPI 与媒体源共享电平；`mixer_panel` 中 `audio_monitors.get(&id).map(|m| m.level_arc())` 天然统一。
- `poll_audio()` 中：设备通道仍走 `restart_audio_monitor()`；媒体通道幂等注入 `AudioMonitor::from_shared(h.audio_level.clone())`，并在路径/循环变化重启解码时替换。

### 3.3 音量 / 静音与推流混音联动

- `src/pcpush_ui/types.rs`：`VideoProps` 增加 `#[serde(default = "default_volume")] pub volume: f32` 与 `#[serde(default)] pub muted: bool`（旧配置缺省 100.0 / false，零迁移成本）。
- `set_audio_volume()` / `audio_is_muted()` / `audio_toggle_mute()`：为 `SourceType::Video` 分支读写 `VideoProps.volume / muted`，并统一同步 `audio_gain.per_source.insert(id, (volume, muted))`（现有设备通道分支不动）。
- **`build_stream_config()` 与 `build_record_config()`**：`self.video_previews.values()` 改为 `self.video_previews.iter()`，将 `VideoAudioSource.id` 从 `format!("video-{}", h.path)` 改为 `id.clone()`（源 id）。这样 `AudioGainState.per_source[源 id]` 与 `VideoAudioGrabber::source_id()` 精确对齐，推流与录制引擎的 MixerBus 自动应用音量/静音，同时消除同路径多源的 id 冲突。

### 3.4 dB 展示组件

`mixer_channel()` 保持三行骨架与左右 8px 对称边距，仅升级「名称行右侧」与「② 电平区」：

1. **名称行右侧**：实时峰值 dB 数字（`-14.2 dB` / 静音 `-∞`），等宽风格 11–12px、`rgb(TEXT_SECONDARY)`，与 dB 条同属 `AudioMeterView` 自驱刷新，避免多实体同步与整窗重绘。
2. **dB 栏**（`AudioMeterView::render()` 输出）：
   - 刻度行 `0 / -12 / -24 / -36 / -48 / -60`（11px，`rgb(TEXT_MUTED)`），对齐 `-60..0 dB` 归一化位置。
   - L / R 两条独立的 7px 高填充条：槽 `rgb(BG_PRIMARY)`；绿 `rgb(BG_SUCCESS)`（`< -12 dB`）、黄 `rgb(BG_WARNING)`（`-12..-3 dB`）、红 `rgb(BG_DANGER)`（`>= -3 dB`）分段着色；白色 2px 峰值保持线按 `peak_hold_norm` 定位。
   - 静音时数字显示 `-∞`、双条归零、峰值线隐藏。
3. **媒体徽标**：`is_media == true` 时在名称后加小号「媒体」标签（`rgb(ACCENT)` 底 + 高对比文字），与设备通道区分；徽标颜色随主题令牌。
4. **CPU 约束**：沿用 160ms 定时器 + 20 段量化 + 2 段迟滞；单条通道元素数控制在 ~12 个 div 内（刻度 6 个文本 + 2 槽 + 2 填充 + 2 峰值线 + 1 读数），不变为每路 20 格分段；空闲 0 重绘。

### 3.5 主题与布局约束

- 全部新增配色走 `rgb()/rgba()` 主题令牌；深浅色实时预览、保存写盘、取消定向回滚机制零改动。
- 混音器容器仍为 `panel_scroll_container_with_gutter(PANEL_SCROLL_IDS[2], 6.0, 11.0)`（左右 8px 实测对称），`sync_scrollbar_mode()` 仍为 `ScrollbarMode::Always`。
- 通道卡片变高（约 64px → 约 92px），溢出时滚动条自然常驻；滚动与拖动 thumb 行为不变。

---

## 4. 分阶段实施清单

### P0 — 数据链路（电平 + 通道 + 增益）

| 文件 | 改动 | 验收 |
|---|---|---|
| `src/streaming/audio_level.rs` | 新增 `ChannelLevel`、`AudioLevel.left/right`、纯函数 `flush_lr()`；`capture_loop` 按 channels 拆 L/R；`AudioMonitor::from_shared()` | 单测覆盖 L/R 拆分、dB 换算、聚合取 max、peak_hold 回落、静音底 -60 |
| `src/streaming/video_file.rs` | `VideoFileHandle` 增 `audio_level`；解码线程入队前更新 L/R 电平（30ms 节流） | 单测/探针：带音轨视频解码时电平非零且左右变化；无音轨时恒 -60 |
| `src/pcpush_ui/types.rs` | `VideoProps` 增 `volume`/`muted`（serde default） | 旧 `scenes.json` 反序列化不报错、默认 100/false |
| `src/pcpush_ui/app.rs` | 新增 `collect_mixer_channels()`；`mixer_panel()`/`poll_audio()` 纳入媒体通道并注入 `AudioMonitor::from_shared()`；`set_audio_volume`/`audio_is_muted`/`audio_toggle_mute` 支持 VideoProps；`build_stream_config`/`build_record_config` 用源 id 作 `VideoAudioSource.id` | 单测 + 实机：媒体通道出现/消失、滑块/静音写回、引擎增益 key 对齐 |

### P1 — dB 展示组件

| 文件 | 改动 | 验收 |
|---|---|---|
| `src/pcpush_ui/audio_meter.rs` | `AudioMeterView` 缓存 L/R 快照；`draw_db_meter()` 渲染刻度 + L/R 双条 + 阈值分段 + 峰值保持 + `-∞`；`AudioMeterView` 承载实时 dB 数字 | 单测覆盖 dB→位置/颜色映射、静音态、峰值保持；实机深浅色可读 |
| `src/pcpush_ui/app.rs` | `mixer_channel()` 增 `is_media` 参数与「媒体」徽标；名称行右端 dB 数字与电平区由 `AudioMeterView` 输出 | 实机：卡片布局不挤压、左右边距仍 8px、滚动条常驻 |

### P2 — 联调、自动化测试与实机点击验证

见第 6 节。

---

## 5. 边界条件与风险

| 风险 | 处理 |
|---|---|
| 同路径多个视频源 | `video_previews`、`AudioGainState.per_source`、`VideoAudioSource.id` 全部以源 id 为键，天然隔离 |
| 未推流时 `AUDIO_QUEUE_CAP` 丢弃旧帧 | 电平在入队前计算，丢弃不影响显示；内存仍封顶 ~2MB |
| 无音轨视频 / 损坏文件 | 以 `h.audio_rate > 0 && h.audio_channels > 0` 判定，不生成通道；解码失败沿用现有 `[VideoPreview] spawn failed` 日志 |
| 静音时 dB 读数 | 显示 `-∞`，双条归零，峰值线隐藏；取消静音后恢复 |
| 老配置缺 `volume`/`muted` | serde `#[serde(default)]` 兜底 100.0 / false |
| 峰值保持回落 | 复用现有 `0.4 dB/次` 回落节奏，与 160ms 刷新配合约 2.5 dB/s |
| CPU 占用 | 每路新增 1 个 30ms 电平计算回调 + 独立实体 160ms 自驱刷新；不触发整窗重绘 |
| 主题切换 | 新色全部走主题令牌；切主题/取消回滚不改变通道结构和滚动条策略 |
| 单声道设备/媒体 | `channels == 1` 时 L=R，两条同步显示，不出现空轨 |

---

## 6. 测试与模拟点击验证矩阵

### 6.1 自动化测试（`cargo test --features live --bin firepush`）

基线 79 passed / 0 failed / 1 ignored，新增用例：

- `audio_level`：`stereo_level_splits_lr_and_aggregates_max` / `peak_hold_decays_and_silence_floor`
- `video_file`：`video_audio_level_updates_without_streaming`（探针短片段，验证未推流时电平变化）
- `app`：`mixer_media_channel_contract`（源码契约：`collect_mixer_channels` 覆盖 `SourceType::Video` + `VideoAudioSource.id == 源 id`）、`poll_audio_media_lifecycle`（sliders/meters/monitors 随源增删 retain）、`mixer_channel_left_and_right_gutter_are_symmetric`（保持 8px 对称与 hover 留白）
- `audio_meter`：`db_to_bar_position_and_threshold_color`、`muted_shows_negative_infinity`

### 6.2 实机模拟点击矩阵（pyautogui + 截图量化）

1. 添加带音轨本地视频 → 混音器出现同名「媒体」通道，未开播时 dB 数字与 L/R 双条实时起伏。
2. 拖动该通道音量滑块、点静音 → 数值与条同步变化；开播验证推流音频增益/静音生效。
3. 删除视频源 → 通道、滑块、电平实体同步消失；切换场景 → 通道跟随当前场景。
4. 添加无音轨视频/图片/文本 → 不生成多余音频通道。
5. 设置 → 外观 → 切浅色实时预览、取消回滚 → 刻度/读数/绿黄红/徽标/滚动条随主题变化且回滚正确，**确认 `prefs.json` 未写盘**。
6. 溢出时滚动条常驻可见、左右 8px 对称边距不变、拖动 thumb 可达末行。
7. 验证后恢复原 `scenes.json` / `prefs.json`。

### 6.3 构建与运行命令

```bash
export PATH="/d/work/weimiao/saas-live/firepush/tmp/sdk/ffmpeg-n8.1-latest-win64-gpl-shared-8.1/bin:$PATH"
export FFMPEG_DIR="D:/work/weimiao/saas-live/firepush/tmp/sdk/ffmpeg-n8.1-latest-win64-gpl-shared-8.1"
export LIBCLANG_PATH="D:/work/weimiao/saas-live/firepush/tmp/pylib/clang/native"
cargo test --features live --bin firepush
cargo build --release --features live
PYTHONPATH="D:/work/weimiao/saas-live/firepush/tmp/pylib" python -c "import pyautogui, PIL; print('ok')"
```

---

## 7. 交付顺序

1. 按 P0 → P1 顺序实施，每阶段编译通过。
2. P2 全量自动化测试连续 3 次 + release 构建。
3. 实机模拟点击/截图量化验证，恢复用户配置。
4. 更新本计划文档的「实施结果」节，commit 并推送 `origin/master`（待用户确认）。

---

## 8. 实施结果（2026-12-23，全部完成）

### 8.1 实际改动文件

| 文件 | 改动摘要 |
|---|---|
| `src/streaming/audio_level.rs` | 新增 `ChannelLevel`、`AudioLevel.left/right`、`flush_lr()`、`accumulate_lr()`、`AudioMonitor::from_shared()`；WASAPI `run_loop` 按交错声道拆 L/R；`AudioLevel::default()` 改为静音底 -60 dB；新增 3 个单测 |
| `src/streaming/video_file.rs` | `VideoFileHandle` 增 `has_audio`（`aidx.is_some()`）与 `audio_level: Arc<Mutex<AudioLevel>>`；解码线程在入队前按交错 f32 PCM 更新 L/R 电平（30ms 节流） |
| `src/pcpush_ui/types.rs` | `VideoProps` 增 `volume`（默认 100.0）与 `muted`（默认 false），`#[serde(default)]` 兼容旧配置 |
| `src/pcpush_ui/source_props.rs` | `VideoProps` 字面量补 `..Default::default()` |
| `src/pcpush_ui/app.rs` | 新增 `MixerChannelInfo` + `collect_mixer_channels()`；`mixer_panel`/`poll_audio` 统一走该口径；媒体通道注入 `AudioMonitor::from_shared()`；`set_audio_volume`/`audio_is_muted`/`audio_toggle_mute` 按 `VideoProps` 读写；`build_stream_config`/`build_record_config` 的 `VideoAudioSource.id` 改为源 id；`mixer_channel` 增「媒体」徽标；`poll_cameras` 仅在视频解码器集合变化时 `cx.notify()`；新增 2 个契约/生命周期单测 |
| `src/pcpush_ui/audio_meter.rs` | `AudioMeterView` 升级为 L/R 双声道快照自驱刷新；新增 `format_db()`、`draw_db_meter()`、阈值分段条（绿 < -12、黄 -12..-3、红 > -3）+ 白色峰值保持线 + 0~-60 刻度 + 实时 dB 读数；新增 3 个单测 |

**与计划的一处修正**：`spawn_video_file` 在无音轨时 `audio_rate/audio_channels` 仍为默认值 `(44100, 2)`，因此有无音轨必须以新增的 `h.has_audio`（即 `aidx.is_some()`）判定，而非 `audio_rate > 0`。

### 8.2 自动化测试

- `cargo test --features live --bin firepush` 连续 3 次 **87 passed / 0 failed / 1 ignored**（实施前基线 79 passed，新增 8 个单测：audio_level 3、audio_meter 3、app 2）。
- `cargo build --release --features live` 通过。
- 编译期踩坑：`audio_meter.rs` 的 `mod tests` 若用 `use super::*`，会把 `gpui::test` 属性宏带进来遮蔽内置 `#[test]`，导致递归上限/栈溢出；改为显式导入后恢复正常，无需修改 `recursion_limit`。

### 8.3 实机模拟点击 + 截图量化验证

临时配置：把原带音轨视频源「本地视频」（`c.mp4`，AAC 音轨 mean -11.4 dB）临时命名为「产品演示.mp4」，并注入无音轨视频 `tmp/test-noaudio.mp4`；验证后已恢复原 `scenes.json`（5 源）/ `prefs.json`（theme=0）。

1. **媒体通道自动生成**：启动后混音器自动出现「产品演示.mp4 [媒体]」通道；无音轨视频未生成通道；首次渲染与解码器就绪间通过 `poll_cameras` 的变更 `cx.notify()` 同步。
2. **dB 栏动态**：深色下读数 `-5.4 dB` / `-0.3 dB` 等实时变化，L/R 双条绿/黄/红分段 + 白色峰值保持线；间隔 0.5s 两帧像素差异 bbox `(156,48,224,101)`、mean `[2.13, 2.68, 1.27]`，确认电平在动；未推流时依然跳动。
3. **静音与音量**：点媒体通道静音 → 读数 `-∞`、双条归零、喇叭变红叉；再点恢复 → 读数与双条恢复；拖动滑块到约 50% → 圆点位置正确，音量写回 `VideoProps` 并同步 `AudioGainState.per_source[源 id]`（与引擎 `VideoAudioGrabber::source_id()` 对齐）。
4. **场景切换**：切到场景 2 → 媒体通道消失，仅剩常驻全局通道；切回场景 1 → 媒体通道恢复。
5. **主题规范**：设置 → 外观 → 选「浅色」实时变色，刻度/读数/徽标/绿黄红随主题令牌变化，`prefs.json` 未写盘；点「取消」定向回滚深色，媒体通道与 dB 条保持不变；左右 8px 对称边距（面板左边界 707 → 卡片左边框 716 / 卡片右边框 932 → 滚动条左缘 941）与 Always 滚动条策略零改动。
