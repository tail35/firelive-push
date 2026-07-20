//! Desktop Audio Capture (cpal WASAPI loopback)

use crate::streaming::{EncodedPacket, PacketKind, StreamingError};
use crate::streaming::traits::AudioGrabber;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub struct DesktopAudioCapture {
    _stream: cpal::Stream,
    sample_recv: flume::Receiver<f32>,
    running: Arc<AtomicBool>,
    sample_rate: u32,
    channels: u16,
    buffer: Vec<f32>,
}

impl DesktopAudioCapture {
    pub fn new(target_sr: u32, target_ch: u16) -> Result<Self, StreamingError> {
        let host = cpal::default_host();
        let device = host
            .input_devices()
            .map_err(|e| StreamingError::Capture(format!("list devices: {e}")))?
            .find(|d| {
                if let Ok(name) = d.name() {
                    name.contains("Stereo Mix")
                        || name.contains("Wave Out")
                        || name.contains("Loopback")
                        || name.contains("混音")
                        || name.contains("立体声")
                } else {
                    false
                }
            })
            .or_else(|| host.default_input_device());

        let device = device.ok_or_else(|| {
            StreamingError::Capture(
                "No desktop audio device found (enable Stereo Mix/Loopback)".to_string(),
            )
        })?;

        let dev_name = device.name().unwrap_or_else(|_| "Unknown".to_string());
        log::info!("[DesktopAudio] Device: {dev_name}");

        let config = device
            .default_input_config()
            .map_err(|e| StreamingError::Capture(format!("config: {e}")))?;

        let sample_rate = config.sample_rate().0;
        let channels = config.channels();
        let stream_config: cpal::StreamConfig = cpal::StreamConfig {
            channels: target_ch.min(channels),
            sample_rate: cpal::SampleRate(target_sr.min(sample_rate)),
            buffer_size: cpal::BufferSize::Default,
        };

        let actual_sr = stream_config.sample_rate.0;
        let actual_ch = stream_config.channels;
        let (tx, rx) = flume::bounded(actual_sr as usize * actual_ch as usize * 2);
        let running = Arc::new(AtomicBool::new(true));
        let r = running.clone();

        let stream = device
            .build_input_stream(
                &stream_config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    if r.load(Ordering::Relaxed) {
                        for &s in data {
                            let _ = tx.try_send(s);
                        }
                    }
                },
                |err| log::error!("[DesktopAudio] stream error: {err}"),
                None,
            )
            .map_err(|e| StreamingError::Capture(format!("build loopback stream: {e}")))?;

        stream
            .play()
            .map_err(|e| StreamingError::Capture(format!("play loopback: {e}")))?;

        log::info!(
            "[DesktopAudio] Started: {actual_sr}Hz {actual_ch}ch ({dev_name})"
        );

        Ok(Self {
            _stream: stream,
            sample_recv: rx,
            running,
            sample_rate: actual_sr,
            channels: actual_ch,
            buffer: Vec::with_capacity(actual_sr as usize * actual_ch as usize / 10),
        })
    }

    pub fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        while let Ok(s) = self.sample_recv.try_recv() {
            self.buffer.push(s);
        }
        let frame_samples = 1024 * self.channels as usize;
        let mut pkts = Vec::new();
        while self.buffer.len() >= frame_samples {
            let chunk: Vec<f32> = self.buffer.drain(..frame_samples).collect();
            pkts.push(EncodedPacket {
                data: bytemuck::cast_slice(&chunk).to_vec(),
                is_keyframe: true,
                timestamp_ms: 0,
                kind: PacketKind::Audio,
            });
        }
        Ok(pkts)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl AudioGrabber for DesktopAudioCapture {
    fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        DesktopAudioCapture::grab_packets(self)
    }
    fn stop(&mut self) {
        DesktopAudioCapture::stop(self);
    }
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn source_id(&self) -> &str {
        "gsys"
    }
}
