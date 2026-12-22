# 摄像头枚举/采集补 DirectShow 支持（MF + DS 双后端）方案

> 记录时间：2026-12-22 20:16
> 基线提交：`93bc1b5`（`feat(ui): 外观样式实时预览与取消回滚，浅色预览舞台改浅灰`）
> 选定方案：**MF + DirectShow 双后端：MF 保持原有物理摄像头，DS 枚举补漏并负责 OBS 虚拟摄像头采集**

## 目标与验收

修复：添加摄像头源 → 右键「设置」→「设备」下拉为 `Please select`，看不到已存在的 `OBS Virtual Camera`，日志报 `CameraCapture::new failed (dev=0 ...): No device`。

验收：下拉能列出 `OBS Virtual Camera`，选中保存后预览出画面；MF 侧原有摄像头行为与属性控制零回归；枚举失败写日志。

## 根因（已实测确认）

- `list_cameras()` 走 `nokhwa::query(ApiBackend::Auto)`，Windows 上 `input-native` 只启用 `input-msmf`（Media Foundation），`MFEnumDeviceSources` 在本机返回 0 个设备。
- `OBS Virtual Camera` 只注册在 DirectShow（`{860BB310-...}\Instance\{A3FCE0F5-...}`），PnP `Camera` 类为空。
- `source_props.rs:109` 的 `unwrap_or_default()` 把失败/空结果静默吞掉，UI 无提示、日志无线索。

## 为什么不走 OpenCV `CAP_DSHOW`

`nokhwa-0.10.11` 的 `opencv_backend.rs:557-564` 在 Windows 上硬编码返回 `CAP_MSMF`，`query.rs:97-98` 对 `ApiBackend::OpenCv` 直接返回 `UnsupportedOperationError`，且只支持 `RequestedFormatType::Exact`。因此给 nokhwa 开 `input-opencv` 不能解决；项目已重度依赖 `windows` crate，直接用 DirectShow COM 无额外运行时 DLL 负担。

## 改动清单

### 1. `Cargo.toml`
为 `windows = "0.58"` 补齐 DirectShow COM 所需 features（如 `Win32_Media_DirectShow`），不引入 OpenCV 运行时依赖。

### 2. 新增 `src/streaming/dshow.rs`（在 `src/streaming/mod.rs` 声明）
DirectShow 枚举与采集：
- 枚举：`CoInitializeEx` → `ICreateDevEnum::CreateClassEnumerator(CLSID_VideoInputDeviceCategory)` → 遍历 `IMoniker` 取 `DisplayName` 与 `IPropertyBag` 的 `FriendlyName`，产出 `ds:<device_path>` 形式的设备 key
- 采集：`IGraphBuilder` + `ISampleGrabber`（`SetBufferSamples(1)`）+ `NullRenderer`，直连源 pin，输出与现有 `CameraCapture::grab()` 一致的 BGRA `VideoFrame`；采集线程内独立 COM 初始化，Drop 时停图并释放 COM 对象

### 3. `src/streaming/capture.rs`
统一设备模型与分派：
- `CameraInfo` 增加 `backend: CameraBackend { Mf, Ds }`；`index` 改为带后端前缀的 key：`mf:0` / `ds:<device_path>`，并让两者保持一致
- `list_cameras()`：先 MF 枚举 → 再 DS 枚举 → 按设备标识去重（**优先 MF**，DS 只补 MF 看不到的设备）；任一后端失败都 `log::warn!` 记录后端名与错误，不再静默
- `CameraCapture::new(device_key: &str, w, h, fps)` 按前缀分派：`mf:` 沿用现有 nokhwa 路径与 `get_all_properties()`；`ds:` 走新模块（属性控制先返回空列表，不影响选设备与出画面）；`grab()` / `Drop` 对外接口不变

### 4. `src/pcpush_ui/types.rs`
`CameraProps.device_index` 语义从纯数字扩展为带前缀 key，默认 `"mf:0"`；读取历史配置时把纯数字 `"0"` 归一化为 `"mf:0"`，保证旧场景不失效。

### 5. `src/pcpush_ui/source_props.rs`
属性对话框全链路：
- `list_cameras()` 错误改为写日志而非 `unwrap_or_default()`；空列表给明确提示
- `dev_idx` 用 `c.index == camera_props.device_index` 匹配（含旧值兼容）
- 硬件属性探测的 `parse::<u32>()` 改成直接传 `&camera_props.device_index`
- 保存时 `device_index` 取选中项的 `c.index`，不再 fallback `"0"`；下拉名对 DS 设备加 `(DirectShow)` 标注

### 6. `src/pcpush_ui/app.rs`
预览采集链路：
- `poll_cameras()` 的 `p.device_index.parse::<u32>().unwrap_or(0)` 改为保留完整 key；`CamPreview::spawn` 参数由 `u32` 改为 `&str`（或 `CameraDeviceKey`），线程名与日志打印 key
- `CamPreview` 记录当前 device key，若配置中设备 key 变化则重建采集线程（避免改设备后仍采旧设备）

## 验证计划

- `cargo test --features live --bin firepush` + 新增单测：key 解析与兼容、`mf:`/`ds:` 分派、MF 空 + DS 有 OBS 时的合并去重与错误日志
- 模拟人工点击矩阵：打开设置 → 下拉出现 `OBS Virtual Camera (DirectShow)` → 选中保存 → `poll_cameras` 分派 DS 采集 → `grab()` 出帧、日志无 `No device`
- 实机验证：重启 firepush，添加摄像头源 → 右键设置 → 选 OBS Virtual Camera → 预览出画面
- `cargo build --release --features live`

## 已知取舍

DS 设备暂不提供亮度/对比度等硬件属性控制（属性区显示为空），MF 物理摄像头保持完整能力；COM 对象的线程归属与释放是主要实现风险点，会在采集线程内独立初始化并严格释放。
