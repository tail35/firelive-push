//! Video/Audio encoder using ffmpeg-next 8.x API

use crate::streaming::{EncodedPacket, PacketKind, StreamingError, VideoFrame, VideoEncodingSettings};
use crate::streaming::traits::{AudioEncoderTrait, VideoEncoderTrait};
use ffmpeg_next as ffmpeg;
use ffmpeg::{codec, encoder, format, frame, picture, software, Dictionary, Packet, Rational};
use std::time::Instant;

// ═══════ Video Encoder (H.264 via ffmpeg) ═══════

pub struct VideoEncoder {
    encoder: encoder::Video,
    scaler: software::scaling::Context,
    input_width: u32,
    input_height: u32,
    output_width: u32,
    output_height: u32,
    fps: u32,
    start_time: Instant,
    packet: Packet,
}

impl VideoEncoder {
    pub fn new(
        input_w: u32,
        input_h: u32,
        output_w: u32,
        output_h: u32,
        fps: u32,
        settings: VideoEncodingSettings,
        bitrate_kbps: u32,
    ) -> Result<Self, StreamingError> {
        ffmpeg::init().map_err(|e| StreamingError::Encoder(format!("ffmpeg::init: {}", e)))?;

        // 按编码器名枚举设备软/硬编码器（libx264 / libx265 / h264_nvenc / h264_qsv / ...）
        let enc_name = settings.encoder.clone();
        let codec = encoder::find_by_name(&enc_name)
            .ok_or_else(|| StreamingError::Encoder(format!("encoder {} not found", enc_name)))?;

        {
            let name = codec.name();
            log::info!("[VideoEncoder] codec: {} (requested: {})", name, enc_name);
        }

        let mut ctx = codec::context::Context::new_with_codec(codec);
        // H.264 over FLV/RTMP 需要 AVCC 格式 + extradata 中的 SPS/PPS（sequence header）。
        // 打开 GLOBAL_HEADER 后 libx264 会生成 extradata 并输出 AVCC 长度前缀包，
        // add_stream_with 拷贝 codecpar 时即可带上正确的 sequence header，SRS 才能识别流。
        // 不加此 flag 时输出 Annex B，手动构造的 stream 缺少 extradata，推流首包后即被拒。
        ctx.set_flags(ffmpeg::codec::flag::Flags::GLOBAL_HEADER);
        let mut encoder = ctx
            .encoder()
            .video()
            .map_err(|e| StreamingError::Encoder(format!("encoder.video: {}", e)))?;

        encoder.set_width(output_w as _);
        encoder.set_height(output_h as _);
        encoder.set_format(format::Pixel::YUV420P);
        encoder.set_frame_rate(Some(Rational(fps as i32, 1)));
        encoder.set_time_base(Rational(1, 1000));
        encoder.set_bit_rate((bitrate_kbps * 1000) as _);
        // 直播链路默认关闭 B 帧，避免 CTS/DTS 重排。这是 AVCodecContext 通用选项
        // （ffmpeg -bf 0），不是 libx264 私有选项，因此由代码直接设置，无需在
        // 「x264 选项」里写 bframes=0。
        encoder.set_max_b_frames(0);

        let mut opts = Dictionary::new();
        // 关键帧间隔：g = interval * fps；0=自动退化为 fps*2
        let g = if settings.keyframe_interval == 0 {
            fps * 2
        } else {
            settings.keyframe_interval * fps
        };
        opts.set("g", &g.to_string());
        // 速率控制：CBR 下固定 maxrate=minrate=bitrate（外加 bufsize）实现恒定码率
        if settings.rate_control.eq_ignore_ascii_case("CBR") {
            let br = (bitrate_kbps * 1000).to_string();
            opts.set("maxrate", &br);
            opts.set("minrate", &br);
            opts.set("bufsize", &(bitrate_kbps * 2000).to_string());
        }

        // 软件编码（x264 / x265）专属参数：CPU 预设 / tune / profile / x264 选项
        let is_x264_x265 = enc_name.contains("x264") || enc_name.contains("x265");
        let is_x264 = enc_name.contains("x264");
        if is_x264_x265 {
            opts.set("preset", settings.cpu_preset.as_str());
            opts.set("tune", settings.tune.as_str());
            opts.set("profile", settings.profile.as_str());

            // GLOBAL_HEADER 会让 ffmpeg 关闭 in-band 参数集，x264 随之自动启用
            // open-gop，在 keyint 边界只输出非 IDR I 帧（NAL=1），导致 HLS/DASH
            // 分片缺 SPS/PPS 黑屏。显式闭合 GOP + 每个 IDR 重复头，使「关键帧间隔」
            // 表单项真正等价于每 N 秒一个可独立解码的 IDR。
            let mut x264_params: Vec<String> = Vec::new();
            if is_x264 {
                x264_params.push("open-gop=0".to_string());
                x264_params.push("repeat-headers=1".to_string());
            }

            // 「x264 选项」：空格分隔 k=v。ffmpeg 已知 AVOption 直接写入 opts，
            // x264 原生参数名（bframes/keyint/scenecut/...）统一汇入 x264-params，
            // 否则会被 AVCodec 静默忽略。用户显式值写在基础值之后，可覆盖基础值。
            for kv in settings.x264_options.split_whitespace() {
                if let Some((k, v)) = kv.split_once('=') {
                    if k.is_empty() {
                        continue;
                    }
                    match k {
                        "x264-params" => x264_params.extend(
                            v.split(':').filter(|s| !s.is_empty()).map(str::to_string),
                        ),
                        "preset" | "tune" | "profile" | "g" | "bf" | "maxrate" | "minrate"
                        | "bufsize" | "crf" | "level" => {
                            opts.set(k, v);
                        }
                        _ => x264_params.push(format!("{}={}", k, v)),
                    }
                }
            }
            if !x264_params.is_empty() {
                opts.set("x264-params", &x264_params.join(":"));
            }
        }

        let opened = encoder
            .open_with(opts)
            .map_err(|e| StreamingError::Encoder(format!("open encoder: {}", e)))?;

        // SwsContext: BGRA -> YUV420P
        let scaler = software::scaling::Context::get(
            format::Pixel::BGRA,
            input_w,
            input_h,
            format::Pixel::YUV420P,
            output_w,
            output_h,
            software::scaling::Flags::BILINEAR,
        )
        .map_err(|e| StreamingError::Encoder(format!("scaler: {}", e)))?;

        Ok(Self {
            encoder: opened,
            scaler,
            input_width: input_w,
            input_height: input_h,
            output_width: output_w,
            output_height: output_h,
            fps,
            start_time: Instant::now(),
            packet: Packet::empty(),
        })
    }

    pub fn encode(&mut self, input: &VideoFrame) -> Result<Vec<EncodedPacket>, StreamingError> {
        // BGRA input -> Video frame via sws_scale
        let mut bgra = frame::Video::empty();
        unsafe {
            bgra.alloc(format::Pixel::BGRA, self.input_width, self.input_height);
        }
        {
            let stride = bgra.stride(0);
            let data_slice = bgra.data_mut(0);
            for row in 0..self.input_height as usize {
                let src_start = row * self.input_width as usize * 4;
                let src_end = src_start + self.input_width as usize * 4;
                if src_end <= input.data.len() {
                    let dst_start = row * stride;
                    data_slice[dst_start..dst_start + self.input_width as usize * 4]
                        .copy_from_slice(&input.data[src_start..src_end]);
                }
            }
        }

        let mut yuv = frame::Video::empty();
        self.scaler
            .run(&bgra, &mut yuv)
            .map_err(|e| StreamingError::Encoder(format!("sws_scale: {}", e)))?;

        let pts = self.start_time.elapsed().as_millis() as i64;
        yuv.set_pts(Some(pts));
        yuv.set_kind(picture::Type::None);

        self.encoder
            .send_frame(&yuv)
            .map_err(|e| StreamingError::Encoder(format!("send_frame: {}", e)))?;

        let mut packets = Vec::new();
        loop {
            match self.encoder.receive_packet(&mut self.packet) {
                Ok(()) => {
                    if let Some(raw) = self.packet.data() {
                        let is_key = self.packet.is_key();
                        // libx264 输出 Annex B（起始码）裸 NALU。ffmpeg 的 flv/rtmp muxer
                        // 会自行用 extract_extradata BSF 解析 Annex B、抽取 SPS/PPS 生成
                        // AVCDecoderConfigurationRecord（sequence header），并把包改写为
                        // AVCC 写出。因此这里【直接透传 Annex B 原始字节】，不要手动做
                        // Annex B→AVCC 转换——手动转换会让 BSF 把 4 字节长度前缀误当成
                        // 数据，报 "Failed to parse header of NALU (type 0)" 导致整包写入失败。
                        // （与 flush() 保持一致：flush 也是直接输出原始字节。）
                        packets.push(EncodedPacket {
                            data: raw.to_vec(),
                            is_keyframe: is_key,
                            timestamp_ms: pts as u64,
                            kind: PacketKind::Video,
                        });
                    }
                }
                Err(e) => {
                    let err_str = format!("{:?}", e);
                    if err_str.contains("EAGAIN") {
                        break;
                    }
                    break;
                }
            }
        }

        Ok(packets)
    }

    pub fn flush(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        self.encoder
            .send_eof()
            .map_err(|e| StreamingError::Encoder(format!("send_eof: {}", e)))?;

        let mut packets = Vec::new();
        loop {
            match self.encoder.receive_packet(&mut self.packet) {
                Ok(()) => {
                    if let Some(data) = self.packet.data() {
                        packets.push(EncodedPacket {
                            data: data.to_vec(),
                            is_keyframe: self.packet.is_key(),
                            timestamp_ms: 0,
                            kind: PacketKind::Video,
                        });
                    }
                }
                Err(e) => {
                    let err_str = format!("{:?}", e);
                    if err_str.contains("EAGAIN") {
                        break;
                    }
                    break;
                }
            }
        }
        Ok(packets)
    }

    pub fn output_resolution(&self) -> (u32, u32) {
        (self.output_width, self.output_height)
    }

    /// 暴露/覆写编码器时钟起点，供录制「视频自定义 + 音频直播旁路」时
    /// 把自定义视频流对齐到直播视频时钟（避免与旁路音频产生恒定偏移）。
    pub fn start_time(&self) -> Instant {
        self.start_time
    }
    pub fn set_start_time(&mut self, t: Instant) {
        self.start_time = t;
    }

    /// 暴露底层 ffmpeg 编码器上下文，供 RTMP muxer 拷入 codecpar（SPS/PPS 等）。
    pub fn context(&self) -> &ffmpeg::codec::Context {
        self.encoder.as_ref()
    }
}

impl VideoEncoderTrait for VideoEncoder {
    fn encode(&mut self, input: &VideoFrame) -> Result<Vec<EncodedPacket>, StreamingError> {
        VideoEncoder::encode(self, input)
    }
    fn flush(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        VideoEncoder::flush(self)
    }
    fn output_resolution(&self) -> (u32, u32) {
        VideoEncoder::output_resolution(self)
    }
}

// ═══════ Audio Encoder (AAC via ffmpeg) ═══════

pub struct AudioEncoder {
    encoder: encoder::Audio,
    resampler: Option<software::resampling::Context>,
    input_sample_rate: u32,
    input_channels: u16,
    frame_samples: usize,
    start_time: Instant,
    packet: Packet,
    /// 已渲染样本数，用于给每个 AAC 包打单调递增的 PTS/DTS（FLV muxer 要求 DTS 单调递增，
    /// 否则报 "non-monotonically increasing DTS" 并拒绝写入）。
    rendered_samples: u64,
}

impl AudioEncoder {
    pub fn new(
        encoder_name: &str,
        sample_rate: u32,
        channels: u16,
        bitrate_kbps: u32,
    ) -> Result<Self, StreamingError> {
        ffmpeg::init().map_err(|e| StreamingError::Encoder(format!("ffmpeg::init: {}", e)))?;

        // 按设置里的音频编码器名称查找；找不到时回退到 AAC（原生一定存在），
        // 确保录制/推流设置里选的音频编码器真正生效（此前写死 AAC，选项被静默忽略）。
        let codec = encoder::find_by_name(encoder_name)
            .or_else(|| encoder::find(codec::Id::AAC))
            .or_else(|| encoder::find_by_name("aac"))
            .ok_or_else(|| {
                StreamingError::Encoder(format!("音频编码器未找到: {}", encoder_name))
            })?;

        let ctx = codec::context::Context::new_with_codec(codec);
        let mut encoder = ctx
            .encoder()
            .audio()
            .map_err(|e| StreamingError::Encoder(format!("encoder.audio: {}", e)))?;

        encoder.set_rate(sample_rate as i32);
        encoder.set_channel_layout(ffmpeg::ChannelLayout::default(channels as i32));
        // ⚠️ AAC 编码器只接受 fltp（planar f32），不接受 packed f32。
        // 采集端（MicCapture/DesktopAudioCapture）产出的是交错(packed) f32，
        // 在 encode_raw_aac 里做去交错后喂给 planar 帧。
        encoder.set_format(format::Sample::F32(format::sample::Type::Planar));
        encoder.set_bit_rate((bitrate_kbps * 1000) as _);
        encoder.set_time_base(Rational(1, sample_rate as i32));

        let opened = encoder
            .open()
            .map_err(|e| StreamingError::Encoder(format!("open: {}", e)))?;

        let frame_size = opened.frame_size() as usize;

        log::info!(
            "[AudioEncoder] encoder={} {}ch/{}Hz/{}kbps, frame_size={}",
            encoder_name,
            channels,
            sample_rate,
            bitrate_kbps,
            frame_size
        );

        Ok(Self {
            encoder: opened,
            resampler: None,
            input_sample_rate: sample_rate,
            input_channels: channels,
            frame_samples: frame_size,
            start_time: Instant::now(),
            packet: Packet::empty(),
            rendered_samples: 0,
        })
    }

    /// AAC 帧样本数（混音总线据此做整帧对齐）。
    pub fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    /// 暴露/覆写已渲染样本数，供录制「音频自定义 + 视频直播旁路」时
    /// 把自定义音频流对齐到直播音频时钟（避免与旁路视频产生恒定偏移）。
    pub fn rendered_samples(&self) -> u64 {
        self.rendered_samples
    }
    pub fn set_rendered_samples(&mut self, n: u64) {
        self.rendered_samples = n;
    }

    /// Encode raw PCM f32 to AAC
    pub fn encode_raw_aac(&mut self, data: &[u8]) -> Result<Vec<EncodedPacket>, StreamingError> {
        // Convert PCM f32 bytes back to f32 samples
        let samples: &[f32] = bytemuck::cast_slice(data);
        let channels = self.input_channels as usize;
        let frame_step = self.frame_samples * channels;

        let mut packets = Vec::new();
        let mut pos = 0;
        while pos + frame_step <= samples.len() {
            let chunk = &samples[pos..pos + frame_step];
            pos += frame_step;

            // AAC 只接受 fltp：构造 planar 帧，并把交错的 chunk 去交错写入每个声道的 plane。
            let mut audio_frame = frame::Audio::new(
                format::Sample::F32(format::sample::Type::Planar),
                self.frame_samples,
                ffmpeg::ChannelLayout::default(self.input_channels as i32),
            );
            audio_frame.set_rate(self.input_sample_rate);
            for c in 0..channels {
                let plane = audio_frame.plane_mut::<f32>(c);
                for i in 0..self.frame_samples {
                    plane[i] = chunk[i * channels + c];
                }
            }

            let pts = self.start_time.elapsed().as_millis() as i64;
            audio_frame.set_pts(Some(pts));

            self.encoder
                .send_frame(&audio_frame)
                .map_err(|e| StreamingError::Encoder(format!("audio send_frame: {}", e)))?;

            loop {
                match self.encoder.receive_packet(&mut self.packet) {
                    Ok(()) => {
                        if let Some(raw) = self.packet.data() {
                            // 原始 AAC 帧（无 ADTS）。muxer 会用编码器 codecpar 的
                            // AudioSpecificConfig 作为 sequence header 发出。
                            // 用已渲染样本数推导单调递增时间戳，避免 FLV muxer 拒绝。
                            let ts_ms = self.rendered_samples * 1000 / self.input_sample_rate as u64;
                            self.rendered_samples += self.frame_samples as u64;
                            packets.push(EncodedPacket {
                                data: raw.to_vec(),
                                is_keyframe: false,
                                timestamp_ms: ts_ms as u64,
                                kind: PacketKind::Audio,
                            });
                        }
                    }
                    Err(e) => {
                        let s = format!("{:?}", e);
                        if s.contains("EAGAIN") {
                            break;
                        }
                        break;
                    }
                }
            }
        }

        Ok(packets)
    }

    pub fn flush(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        self.encoder
            .send_eof()
            .map_err(|e| StreamingError::Encoder(format!("audio send_eof: {}", e)))?;

        let mut packets = Vec::new();
        loop {
            match self.encoder.receive_packet(&mut self.packet) {
                Ok(()) => {
                    if let Some(d) = self.packet.data() {
                        packets.push(EncodedPacket {
                            data: d.to_vec(),
                            is_keyframe: true,
                            timestamp_ms: 0,
                            kind: PacketKind::Audio,
                        });
                    }
                }
                Err(e) => {
                    let s = format!("{:?}", e);
                    if s.contains("EAGAIN") {
                        break;
                    }
                    break;
                }
            }
        }
        Ok(packets)
    }
}

impl AudioEncoderTrait for AudioEncoder {
    fn encode_raw_aac(&mut self, data: &[u8]) -> Result<Vec<EncodedPacket>, StreamingError> {
        AudioEncoder::encode_raw_aac(self, data)
    }
    fn flush(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        AudioEncoder::flush(self)
    }
}

impl AudioEncoder {
    /// 暴露底层 ffmpeg 编码器上下文，供 RTMP muxer 拷入 codecpar（AudioSpecificConfig）。
    pub fn context(&self) -> &ffmpeg::codec::Context {
        self.encoder.as_ref()
    }
}

// ── RTMP/FLV 封装说明 ──
// ffmpeg 的 H.264/AAC 编码器输出是「裸流」（视频=Annex B 起始码 NALU；音频=raw AAC）。
// 推流侧（`pusher.rs` 的 ffmpeg flv/rtmp muxer）会自行处理 Annex B→AVCC 的封装与
// AudioSpecificConfig 的 sequence header 生成，因此编码器这里直接透传原始字节即可，
// 不要手动做 NALU 拆分/AVCC 长度前缀转换（否则 muxer 的 extract_extradata BSF 会误读）。

