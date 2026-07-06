//! RTMP stream pusher using rml_rtmp v0.8.0
//! Handles TCP connection, RTMP handshake, connect, publish, and A/V push.

use crate::streaming::traits::StreamPusher;
use crate::streaming::StreamingError;
use bytes::Bytes;
use rml_rtmp::{
    handshake::{Handshake, HandshakeProcessResult, PeerType},
    sessions::{
        ClientSession, ClientSessionConfig, ClientSessionEvent, ClientSessionResult,
        PublishRequestType, StreamMetadata,
    },
    time::RtmpTimestamp,
};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub struct RtmpPusher {
    tcp: TcpStream,
    session: ClientSession,
    connected: bool,
}

impl RtmpPusher {
    /// Send a single RTMP chunk packet
    fn send_packet(&mut self, packet: &rml_rtmp::chunk_io::Packet) -> Result<(), StreamingError> {
        self.tcp
            .write_all(&packet.bytes)
            .map_err(|e| StreamingError::Pusher(format!("TCP write: {}", e)))
    }

    /// Read from TCP and feed to session
    fn recv_and_process(&mut self) -> Result<Vec<ClientSessionResult>, StreamingError> {
        let mut buf = [0u8; 8192];
        match self.tcp.read(&mut buf) {
            Ok(0) => Err(StreamingError::Pusher("TCP disconnected".to_string())),
            Ok(n) => self
                .session
                .handle_input(&buf[..n])
                .map_err(|e| StreamingError::Rtmp(format!("handle_input: {:?}", e))),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(Vec::new()),
            Err(e) => Err(StreamingError::Pusher(format!("TCP read: {}", e))),
        }
    }

    /// Process session results (send outbound, collect events)
    fn process_results(
        &mut self,
        results: Vec<ClientSessionResult>,
    ) -> Result<Vec<ClientSessionEvent>, StreamingError> {
        let mut events = Vec::new();
        for result in results {
            match result {
                ClientSessionResult::OutboundResponse(packet) => {
                    self.send_packet(&packet)?;
                }
                ClientSessionResult::RaisedEvent(event) => {
                    events.push(event);
                }
                _ => {
                    log::debug!("[RTMP] Unhandled result: {:?}", result);
                }
            }
        }
        Ok(events)
    }

    /// Wait for a specific event type
    fn wait_for_event(
        &mut self,
        predicate: fn(&ClientSessionEvent) -> bool,
        timeout_ms: u64,
    ) -> Result<Vec<ClientSessionEvent>, StreamingError> {
        let start = std::time::Instant::now();
        let mut all_events = Vec::new();

        loop {
            let results = self.recv_and_process()?;
            let events = self.process_results(results)?;

            for ev in events {
                if predicate(&ev) {
                    all_events.push(ev);
                    return Ok(all_events);
                }
                all_events.push(ev);
            }

            if start.elapsed().as_millis() as u64 > timeout_ms {
                return Err(StreamingError::Pusher(format!(
                    "RTMP event timeout ({}ms)",
                    timeout_ms
                )));
            }

            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_connection_accepted(&mut self) -> Result<(), StreamingError> {
        let events = self.wait_for_event(
            |ev| matches!(ev, ClientSessionEvent::ConnectionRequestAccepted),
            8000,
        )?;
        for ev in &events {
            log::debug!("[RTMP] connect event: {:?}", ev);
        }
        Ok(())
    }

    fn wait_for_publish_accepted(&mut self) -> Result<(), StreamingError> {
        let events = self.wait_for_event(
            |ev| matches!(ev, ClientSessionEvent::PublishRequestAccepted),
            8000,
        )?;
        for ev in &events {
            log::debug!("[RTMP] publish event: {:?}", ev);
        }
        Ok(())
    }
}

impl RtmpPusher {
    pub fn connect(url: &str, app_name: &str, stream_key: &str) -> Result<Self, StreamingError> {
        log::info!(
            "[RTMP] Connecting {} (app={}, key={})",
            url,
            app_name,
            stream_key
        );

        // Parse URL: rtmp://host:port/app/stream_key
        let without = url
            .strip_prefix("rtmp://")
            .ok_or_else(|| StreamingError::Pusher(format!("Invalid RTMP URL: {}", url)))?;

        let (host_port, _path) = without.split_once('/').unwrap_or((without, ""));

        let addr = if host_port.contains(':') {
            host_port.to_string()
        } else {
            format!("{}:1935", host_port)
        };

        log::info!("[RTMP] TCP connect {}", addr);

        // TCP connect
        let tcp = TcpStream::connect(&addr)
            .map_err(|e| StreamingError::Pusher(format!("TCP connect {}: {}", addr, e)))?;

        tcp.set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| StreamingError::Pusher(format!("set_read_timeout: {}", e)))?;

        // RTMP handshake
        let mut handshake = Handshake::new(PeerType::Client);
        let c0c1 = handshake
            .generate_outbound_p0_and_p1()
            .map_err(|e| StreamingError::Rtmp(format!("C0C1: {:?}", e)))?;

        let mut tcp = tcp;
        tcp.write_all(&c0c1)
            .map_err(|e| StreamingError::Pusher(format!("Send C0C1: {}", e)))?;

        // Receive S0S1S2, send C2
        let mut recv_buf = [0u8; 4096];
        loop {
            let n = tcp
                .read(&mut recv_buf)
                .map_err(|e| StreamingError::Pusher(format!("Handshake recv: {}", e)))?;

            match handshake
                .process_bytes(&recv_buf[..n])
                .map_err(|e| StreamingError::Rtmp(format!("Handshake process: {:?}", e)))?
            {
                HandshakeProcessResult::InProgress { response_bytes } => {
                    if !response_bytes.is_empty() {
                        tcp.write_all(&response_bytes)
                            .map_err(|e| StreamingError::Pusher(format!("Send handshake: {}", e)))?;
                    }
                }
                HandshakeProcessResult::Completed {
                    response_bytes,
                    remaining_bytes: _,
                } => {
                    if !response_bytes.is_empty() {
                        tcp.write_all(&response_bytes)
                            .map_err(|e| StreamingError::Pusher(format!("Send C2: {}", e)))?;
                    }
                    break;
                }
            }
        }

        log::info!("[RTMP] Handshake completed");

        // Set non-blocking for RTMP session
        tcp.set_nonblocking(true)
            .map_err(|e| StreamingError::Pusher(format!("set_nonblocking: {}", e)))?;

        // Create RTMP session
        let config = ClientSessionConfig::new();
        let (session, initial_results) = ClientSession::new(config)
            .map_err(|e| StreamingError::Rtmp(format!("ClientSession::new: {:?}", e)))?;

        let mut pusher = Self {
            tcp,
            session,
            connected: false,
        };

        // Process initial results
        let _ = pusher.process_results(initial_results)?;

        // Send connect request
        let result = pusher
            .session
            .request_connection(app_name.to_string())
            .map_err(|e| StreamingError::Rtmp(format!("request_connection: {:?}", e)))?;

        let results = vec![result];
        let _ = pusher.process_results(results)?;

        // Wait for _result
        pusher.wait_for_connection_accepted()?;
        log::info!("[RTMP] connect accepted");

        // Send publish request
        let result = pusher
            .session
            .request_publishing(stream_key.to_string(), PublishRequestType::Live)
            .map_err(|e| StreamingError::Rtmp(format!("request_publishing: {:?}", e)))?;

        let results = vec![result];
        let _ = pusher.process_results(results)?;

        // Wait for publish accepted
        pusher.wait_for_publish_accepted()?;

        pusher.connected = true;
        log::info!("[RTMP] publish accepted, streaming ready");

        // Send metadata
        let mut metadata = StreamMetadata::new();
        metadata.video_width = Some(1920);
        metadata.video_height = Some(1080);
        metadata.video_codec_id = Some(7); // AVC
        metadata.video_frame_rate = Some(30.0);
        metadata.video_bitrate_kbps = Some(2500);
        metadata.audio_codec_id = Some(10); // AAC
        metadata.audio_bitrate_kbps = Some(128);
        metadata.audio_sample_rate = Some(44100);
        metadata.audio_channels = Some(2);
        metadata.audio_is_stereo = Some(true);
        metadata.encoder = Some("firepush-gpui".to_string());

        match pusher.session.publish_metadata(&metadata) {
            Ok(result) => {
                let results = vec![result];
                let _ = pusher.process_results(results);
            }
            Err(e) => log::warn!("[RTMP] publish_metadata: {:?}", e),
        }

        Ok(pusher)
    }

    pub fn push_video(
        &mut self,
        data: &[u8],
        timestamp_ms: u32,
        _is_keyframe: bool,
    ) -> Result<(), StreamingError> {
        if !self.connected {
            return Err(StreamingError::Pusher("RTMP not connected".to_string()));
        }
        let ts = RtmpTimestamp::new(timestamp_ms);
        match self
            .session
            .publish_video_data(Bytes::copy_from_slice(data), ts, false)
        {
            Ok(result) => {
                let results = vec![result];
                self.process_results(results)?;
            }
            Err(e) => {
                return Err(StreamingError::Rtmp(format!("publish_video_data: {:?}", e)))
            }
        }

        // Drain inbound
        match self.recv_and_process() {
            Ok(results) => {
                let _ = self.process_results(results);
            }
            Err(_) => {}
        }
        Ok(())
    }

    pub fn push_audio(&mut self, data: &[u8], timestamp_ms: u32) -> Result<(), StreamingError> {
        if !self.connected {
            return Err(StreamingError::Pusher("RTMP not connected".to_string()));
        }
        let ts = RtmpTimestamp::new(timestamp_ms);
        match self
            .session
            .publish_audio_data(Bytes::copy_from_slice(data), ts, false)
        {
            Ok(result) => {
                let results = vec![result];
                self.process_results(results)?;
            }
            Err(e) => {
                return Err(StreamingError::Rtmp(format!("publish_audio_data: {:?}", e)))
            }
        }
        Ok(())
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
        if let Ok(results) = self.session.stop_publishing() {
            for result in results {
                if let ClientSessionResult::OutboundResponse(packet) = result {
                    let _ = self.tcp.write_all(&packet.bytes);
                }
            }
        }
        let _ = self.tcp.shutdown(std::net::Shutdown::Both);
        log::info!("[RTMP] Disconnected");
    }

    fn is_connected(&self) -> bool {
        self.connected
    }
}

impl StreamPusher for RtmpPusher {
    fn connect(url: &str, app_name: &str, stream_key: &str) -> Result<Self, StreamingError>
    where
        Self: Sized,
    {
        RtmpPusher::connect(url, app_name, stream_key)
    }
    fn push_video(
        &mut self,
        data: &[u8],
        timestamp_ms: u32,
        is_keyframe: bool,
    ) -> Result<(), StreamingError> {
        RtmpPusher::push_video(self, data, timestamp_ms, is_keyframe)
    }
    fn push_audio(&mut self, data: &[u8], timestamp_ms: u32) -> Result<(), StreamingError> {
        RtmpPusher::push_audio(self, data, timestamp_ms)
    }
    fn disconnect(&mut self) {
        RtmpPusher::disconnect(self);
    }
    fn is_connected(&self) -> bool {
        RtmpPusher::is_connected(self)
    }
}
