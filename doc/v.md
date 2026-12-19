# 本地视频源（Local Video）实施计划

> 状态：待实施（本文件仅为方案，不含代码改动）
> 目标：为「本地视频」源补齐路径选择、循环播放、配置持久化、预览图层播放、推流音视频合流五项能力。
> UI 设计稿：`Ui.html`（可直接在浏览器打开预览）。

---

## 1. 现状调研结论（代码事实）

| 项 | 现状 | 代码位置 |
|---|---|---|
| 源类型 | `SourceType::Video` 已存在，但属性窗口**无任何专用控件** | `src/pcpush_ui/types.rs:315-318` |
| 属性窗口 | 仅 Camera / Image / Screen 有专用 section；Video 走通用分支，只剩「源名称」 | `src/pcpush_ui/source_props.rs:266-282, 332-349` |
| 文件选择 | `rfd::FileDialog` 已引入，图片源「浏览」按钮可复用 | `src/pcpush_ui/source_props.rs:536-542`；Cargo.toml `rfd = "0.15"` |
| 配置持久化 | 每个源已有 `config: serde_json::Value`，随 `scenes.json` 整体保存/加载 | `src/pcpush_ui/types.rs:122-134`；`src/pcpush_ui/config.rs:602-625` |
| 预览合成 | `composite_preview` 只收集 `Camera` / `Screen` 两类源进画布 | `src/pcpush_ui/app.rs:339-362` |
| 推流视频 | 推流引擎读**共享画布**（`composite_preview` 输出），进画布即进推流 | `src/streaming/mod.rs:519` |
| 推流音频 | `MixerBus` 混流总线，多路 PCM 求和 + 各源增益 | `src/streaming/mixer.rs`；`src/streaming/mod.rs:582, 813` |

**核心洞察**：视频链路无需改推流引擎——只要把本地视频的解码帧喂进现有「共享画布」，预览和推流会同时生效。音频则需新增一路解码源接入 `MixerBus`。

---

## 2. 五项需求与落地方案

### 需求 1：视频路径编辑框 + 浏览按钮

- 在 `source_props.rs` 新增 `video_sections()`，仿 `image_sections()` 结构：
  - 「文件」分组：`Input`（只读，显示路径）+「浏览」按钮（`rfd::FileDialog::new().pick_file()`，不显示格式说明文案）
  - 选中后写入 `VideoProps.path`，并回填输入框
- `SourceType::Video` 的属性窗口渲染分支加 `.when(self.source_type == SourceType::Video, |w| w.children(video_sections(self, cx)))`
- 新增 `VideoProps` 结构（在 `source_props.rs` 或 `types.rs`），字段：`path: String`、`loop_play: bool`

### 需求 2：循环播放 Checkbox

- 在「文件」分组内加 `Checkbox`（gpui-component 的 `Checkbox`），标签「循环播放」，绑定 `VideoProps.loop_play`
- 语义：解码到文件尾时，若 `loop_play=true` 则 seek 到 0 重播；否则停在末帧（或黑帧，需明确，见 §6 待确认）

### 需求 3：配置持久化（按现有分类规则）

- 复用 `PcpushSource.config: serde_json::Value`，不做新文件：
  ```json
  { "path": "D:\\videos\\demo.mp4", "loop_play": true }
  ```
- 保存：`source_props.rs` 的 `apply()` 中，`SourceType::Video` 分支序列化 `VideoProps` 写回 source.config，触发 `bump_scene_rev()` → `save_scenes()` 落盘到 `%APPDATA%/firepush/config/scenes.json`
- 恢复：`open_source_props_window` 初始化时，从 `source.config` 反序列化 `VideoProps`（缺失字段用 `#[serde(default)]` 兜底）
- 遵守仓库规范：不新建配置文件分类，沿用 `scenes.json` 的源级 config

### 需求 4：预览区图层播放

- 新增 `VideoPreview`（仿 `CameraPreview` / `ScreenPreview`，见 `app.rs:151-216`）：
  - 持 `latest: Arc<Mutex<Option<Arc<VideoFrame>>>>` + `updated: Arc<AtomicBool>`
  - 独立解码线程：用 ffmpeg 解码文件 → 按 fps 节流 → 写入 `latest`（循环播放时 seek 0 重来）
  - 生命周期：源被添加/可见时启动线程；源删除/不可见时停线程
- `composite_preview` 的 `match s.source_type` 增加 `SourceType::Video` 分支，从 `app.video_previews.get(&s.id)` 取 `latest_arc()` / `updated_arc()`
- 复用现有变换（x/y/width/height/scale/alpha），与摄像头/屏幕源同一套缩放合成逻辑

### 需求 5：推流时音视频合并到主流

**视频**：需求 4 完成后自动生效——推流引擎读共享画布，本地视频图层会随之进入推流画面（含缩放/位置/透明度）。

**音频**：需新增一路解码源接入混流：
- 解码线程在解视频帧的同时，解出 AAC/PCM 音频帧，重采样到 `audio_mix_rate`（44100）/ `audio_mix_channels`（2）
- 作为新的 `AudioSource` 接入 `MixerBus`（`src/streaming/mixer.rs`），与其他音源求和
- 增益由现有 mixer 面板的 `AudioGainState` 控制（新增一条通道，显示名「本地视频」）
- 关键：音频时钟需与视频同步（以解码时间戳为基准），避免长时间推流音画漂移

---

## 3. 改动文件清单

| 文件 | 改动 |
|---|---|
| `src/pcpush_ui/types.rs` | 新增 `VideoProps`（path / loop_play） |
| `src/pcpush_ui/source_props.rs` | 新增 `video_sections()`（路径输入 + 浏览 + 循环 Checkbox）、`apply()` 的 Video 分支、初始化反序列化 |
| `src/pcpush_ui/app.rs` | 新增 `VideoPreview` 结构 + 解码线程管理；`composite_preview` 加 Video 分支；音频通道接入 mixer |
| `src/streaming/` 下新增 `video_file.rs`（或并入现有模块） | 本地视频解码线程（ffmpeg 解码 + 循环 + 音频帧输出） |
| `src/streaming/mixer.rs` / `mod.rs` | 新增本地视频音频源接入（若现有 MixerBus 已支持动态源则仅注册） |

---

## 4. 实施顺序（建议）

1. **配置层**：`VideoProps` + 属性窗口 UI + 持久化（需求 1/2/3）——可独立验证「填了路径下次打开还在」
2. **视频预览层**：解码线程 + `VideoPreview` + `composite_preview` 分支（需求 4）——验证预览区能播
3. **推流视频**：确认共享画布自动带入（需求 5 视频部分）——跑一次端到端推流验证
4. **音频合流**：解码音频接入 MixerBus（需求 5 音频部分）——验证音画同步
5. **收尾**：release 构建 + 手动测试 + 按 agents.md 规范提交（buildcode+1）

---

## 5. 验证清单

- [ ] 属性窗口：路径框 + 浏览按钮 + 循环 Checkbox 都在
- [ ] 选文件 → 应用 → 确定 → 重开属性窗口，路径/循环状态恢复
- [ ] `%APPDATA%/firepush/config/scenes.json` 中该源 config 含 path / loop_play
- [ ] 预览区按设定的 x/y/尺寸显示并播放视频，循环生效
- [ ] 摄像头/屏幕源与本地视频源叠加顺序正确
- [ ] 推流到 SRS，画面含本地视频图层
- [ ] 推流音频含本地视频音轨，无音画漂移
- [ ] 删除/隐藏源后解码线程正确退出（无资源泄漏）

---

## 6. 待确认（需用户拍板）

1. **非循环到结尾的行为**：停在末帧 / 黑帧 / 自动隐藏该图层？建议停在末帧。
2. **音频来源**：视频自带音轨混入主流时，是否保留麦克风/系统声音同时混？默认全部混合（可各自调增益）。
3. **多实例**：是否允许同一场景添加多个本地视频源同时解码播放？建议允许（每个源独立解码线程）。
4. **支持格式范围**：`rfd` 不设格式过滤（UI 不显示格式说明），任何文件都能选；实际能否解码取决于你编译的 FFmpeg（当前 BtbN full_build 全支持）。
5. **解码性能**：4K 高码率视频可能吃 CPU，是否需要限制最大分辨率或提供「预览降帧、推流全帧」选项。

---

## 7. 风险与约束

- `composite_preview` 有缓存机制（`scene_rev` + `need_composite`），需在视频新帧到达时正确置 `updated`，否则预览不刷新
- 解码线程与主线程的帧传递用 `Arc<Mutex<Option<Arc<VideoFrame>>>>`，与现有 CameraPreview 一致，避免大帧频繁拷贝
- FFmpeg 解码需 `avcodec` 的 demuxer/decoder，当前 SDK 已含（full_build）
- 音频同步是最大技术风险点，建议先做视频、音频分两阶段验证
