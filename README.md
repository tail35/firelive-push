# firepush

基于 GPUI 的桌面直播推流客户端（Windows）。提供多场景管理、摄像头 / 屏幕 / 麦克风 / 本地视频源采集、实时预览合成，以及 RTMP 推流与录制能力。

## 功能

- 多场景（scene）管理，场景内自由组合视频源
- 摄像头、屏幕捕获、麦克风、本地视频文件采集
- 实时预览与画面合成
- RTMP 推流（需启用 `live` feature）
- 录制、音频电平表、源属性配置
- 原生 Windows 桌面体验（GPUI + gpui-component）

## 许可（重要）

本项目为 **source-available（源码可见）**，采用 [PolyForm Noncommercial License 1.0.0](./LICENSE)：

| 场景 | 费用 |
|---|---|
| 个人学习 / 研究 / 测试 / 非营利组织 | 免费 |
| **任何商业用途**（含公司内部使用、集成进商业产品、转售、盈利性部署等） | **需付费取得商业授权，详见 [COMMERCIAL_LICENSE.md](./COMMERCIAL_LICENSE.md)** |

> 本项目**不是**开源软件（non-commercial 许可不符合 OSI 开源定义）。源码公开供学习与非商业使用；**只要用于商业，就必须付费授权**。
>
> 商业授权咨询邮箱：**2565557657@qq.com**

## 构建

需要 Rust 工具链。推流管线依赖 FFmpeg SDK 与 libclang，构建时需显式指定：

```bash
FFMPEG_DIR="/path/to/ffmpeg-sdk" \
LIBCLANG_PATH="/path/to/libclang/native" \
cargo build --release --features live
```

- `FFMPEG_DIR` 指向含 `lib/`（`.lib`）与 `include/` 的 FFmpeg SDK，供 `ffmpeg-sys-next` 链接（绕过 pkg-config）。
- `LIBCLANG_PATH` 指向 `libclang.dll` 所在目录，供 bindgen 使用。

产物位于 `target/release/`：

- `firepush.exe` — 主程序
- `firepush-launcher.exe` — 启动器（拉起主程序并居中显示窗口）

## 技术栈

Rust 2024 edition / GPUI 0.3 / gpui-component / ffmpeg-next / rml_rtmp / Windows API
