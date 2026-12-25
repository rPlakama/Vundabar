//! Android NDK native media pipeline bridge (`AMediaCodec` + `ANativeWindow` +
//! `AAudio`) with audio-master A/V presentation sync.
//!
//! On `target_os = "android"`, binds directly against Android's stable API 26+
//! C NDK libraries (`libmediandk.so`, `libaaudio.so`, `libandroid.so`) for
//! zero-copy hardware video decode to `SurfaceView`'s `ANativeWindow` and
//! low-latency `AAudio` PCM output. On host Linux (`cargo test`), provides a
//! deterministic clock/decoder stub so the full player engine is unit-tested
//! without an Android device.

use crate::player::{DemuxPacket, DemuxTrack};

/// Map MKV/MP4 codec identifiers to Android `AMediaCodec` MIME types.
#[must_use]
pub fn codec_id_to_mime(codec_id: &str) -> Option<&'static str> {
    let lower = codec_id.trim().to_ascii_lowercase();
    match lower.as_str() {
        "v_mpeg4/iso/avc" | "avc1" | "avc3" | "h264" => Some("video/avc"),
        "v_mpegh/iso/hevc" | "hvc1" | "hev1" | "hevc" | "h265" => Some("video/hevc"),
        "v_vp9" | "vp09" | "vp9" => Some("video/x-vnd.on2.vp9"),
        "v_av1" | "av01" | "av1" => Some("video/av01"),
        "a_aac" | "mp4a" | "aac" => Some("audio/mp4a-latm"),
        "a_opus" | "opus" => Some("audio/opus"),
        "a_mpeg/l3" | "mp3" => Some("audio/mpeg"),
        "a_flac" | "flac" => Some("audio/flac"),
        "a_ac3" | "ac-3" | "ac3" => Some("audio/ac3"),
        "a_eac3" | "ec-3" | "eac3" => Some("audio/eac3"),
        "a_vorbis" | "vorbis" => Some("audio/vorbis"),
        _ => None,
    }
}

/// Audio-master presentation clock used to synchronize video frames to audio.
#[derive(Debug, Clone)]
pub struct AvSyncClock {
    audio_pts_us: i64,
    rate: f32,
    dropped_frames: u64,
}

impl Default for AvSyncClock {
    fn default() -> Self {
        Self {
            audio_pts_us: 0,
            rate: 1.0,
            dropped_frames: 0,
        }
    }
}

/// Frame presentation action computed by [`AvSyncClock::classify_video_frame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameAction {
    /// Render immediately (or schedule via `AMediaCodec_releaseOutputBufferAtTime`).
    RenderNow,
    /// Frame is early by `wait_us` microseconds.
    WaitUs(u64),
    /// Frame is late beyond threshold (> 45ms) — drop to preserve A/V sync.
    Drop,
}

impl AvSyncClock {
    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.clamp(0.25, 4.0);
    }

    pub fn update_audio_pts(&mut self, pts_us: i64) {
        self.audio_pts_us = pts_us.max(0);
    }

    pub fn reset(&mut self, pts_us: i64) {
        self.audio_pts_us = pts_us.max(0);
    }

    #[must_use]
    pub fn audio_pts_ms(&self) -> i64 {
        self.audio_pts_us / 1_000
    }

    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    /// Classify a decoded video frame against the master audio clock.
    pub fn classify_video_frame(&mut self, video_pts_us: i64) -> FrameAction {
        let diff_us = video_pts_us - self.audio_pts_us;
        if diff_us < -45_000 {
            self.dropped_frames = self.dropped_frames.saturating_add(1);
            FrameAction::Drop
        } else if diff_us > 15_000 {
            let scaled = ((diff_us as f64) / f64::from(self.rate)).round() as u64;
            FrameAction::WaitUs(scaled.min(250_000))
        } else {
            FrameAction::RenderNow
        }
    }
}

/// Opaque native hardware decode pipeline handle (Android NDK or host test stub).
#[cfg(target_os = "android")]
mod imp {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::ptr::NonNull;

    use super::{AvSyncClock, DemuxPacket, DemuxTrack, FrameAction, codec_id_to_mime};

    #[repr(C)]
    struct AMediaCodec {
        _private: [u8; 0],
    }
    #[repr(C)]
    struct AMediaFormat {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct ANativeWindow {
        _private: [u8; 0],
    }
    #[repr(C)]
    struct AAudioStreamBuilder {
        _private: [u8; 0],
    }
    #[repr(C)]
    struct AAudioStream {
        _private: [u8; 0],
    }
    #[repr(C)]
    #[derive(Default)]
    struct AMediaCodecBufferInfo {
        offset: i32,
        size: i32,
        presentation_time_us: i64,
        flags: u32,
    }

    #[link(name = "mediandk")]
    unsafe extern "C" {
        fn AMediaCodec_createDecoderByType(mime_type: *const c_char) -> *mut AMediaCodec;
        fn AMediaCodec_configure(
            codec: *mut AMediaCodec,
            format: *const AMediaFormat,
            surface: *mut ANativeWindow,
            crypto: *mut c_void,
            flags: u32,
        ) -> c_int;
        fn AMediaCodec_start(codec: *mut AMediaCodec) -> c_int;
        fn AMediaCodec_flush(codec: *mut AMediaCodec) -> c_int;
        fn AMediaCodec_stop(codec: *mut AMediaCodec) -> c_int;
        fn AMediaCodec_delete(codec: *mut AMediaCodec) -> c_int;
        fn AMediaCodec_dequeueInputBuffer(codec: *mut AMediaCodec, timeout_us: i64) -> isize;
        fn AMediaCodec_getInputBuffer(
            codec: *mut AMediaCodec,
            idx: usize,
            out_size: *mut usize,
        ) -> *mut u8;
        fn AMediaCodec_queueInputBuffer(
            codec: *mut AMediaCodec,
            idx: usize,
            offset: usize,
            size: usize,
            time: u64,
            flags: u32,
        ) -> c_int;
        fn AMediaCodec_dequeueOutputBuffer(
            codec: *mut AMediaCodec,
            info: *mut AMediaCodecBufferInfo,
            timeout_us: i64,
        ) -> isize;
        fn AMediaCodec_getOutputBuffer(
            codec: *mut AMediaCodec,
            idx: usize,
            out_size: *mut usize,
        ) -> *mut u8;
        fn AMediaCodec_releaseOutputBuffer(
            codec: *mut AMediaCodec,
            idx: usize,
            render: bool,
        ) -> c_int;
        fn AMediaFormat_new() -> *mut AMediaFormat;
        fn AMediaFormat_delete(format: *mut AMediaFormat) -> c_int;
        fn AMediaFormat_setString(
            format: *mut AMediaFormat,
            name: *const c_char,
            value: *const c_char,
        );
        fn AMediaFormat_setInt32(format: *mut AMediaFormat, name: *const c_char, value: i32);
        fn AMediaFormat_setBuffer(
            format: *mut AMediaFormat,
            name: *const c_char,
            data: *const c_void,
            size: usize,
        );
    }

    #[link(name = "android")]
    unsafe extern "C" {
        pub fn ANativeWindow_fromSurface(
            env: *mut c_void,
            surface: *mut c_void,
        ) -> *mut ANativeWindow;
        pub fn ANativeWindow_release(window: *mut ANativeWindow);
    }

    #[link(name = "aaudio")]
    unsafe extern "C" {
        fn AAudio_createStreamBuilder(builder: *mut *mut AAudioStreamBuilder) -> c_int;
        fn AAudioStreamBuilder_setSampleRate(builder: *mut AAudioStreamBuilder, rate: i32);
        fn AAudioStreamBuilder_setChannelCount(builder: *mut AAudioStreamBuilder, count: i32);
        fn AAudioStreamBuilder_setFormat(builder: *mut AAudioStreamBuilder, format: i32);
        fn AAudioStreamBuilder_openStream(
            builder: *mut AAudioStreamBuilder,
            stream: *mut *mut AAudioStream,
        ) -> c_int;
        fn AAudioStreamBuilder_delete(builder: *mut AAudioStreamBuilder) -> c_int;
        fn AAudioStream_requestStart(stream: *mut AAudioStream) -> c_int;
        fn AAudioStream_requestPause(stream: *mut AAudioStream) -> c_int;
        fn AAudioStream_requestFlush(stream: *mut AAudioStream) -> c_int;
        fn AAudioStream_write(
            stream: *mut AAudioStream,
            buffer: *const c_void,
            num_frames: i32,
            timeout_nanos: i64,
        ) -> i32;
        fn AAudioStream_close(stream: *mut AAudioStream) -> c_int;
    }

    /// Safe RAII wrapper around `ANativeWindow` + video/audio `AMediaCodec` + `AAudioStream`.
    pub struct NativePipeline {
        window: Option<NonNull<ANativeWindow>>,
        video_codec: Option<NonNull<AMediaCodec>>,
        audio_codec: Option<NonNull<AMediaCodec>>,
        audio_stream: Option<NonNull<AAudioStream>>,
        audio_channels: i32,
    }

    // SAFETY: NativePipeline is always accessed exclusively under a Mutex on the
    // dedicated native media worker; Android NDK codec/window handles are safe
    // to send across threads when externally synchronized.
    unsafe impl Send for NativePipeline {}

    impl Default for NativePipeline {
        fn default() -> Self {
            Self::new()
        }
    }

    impl NativePipeline {
        pub fn new() -> Self {
            Self {
                window: None,
                video_codec: None,
                audio_codec: None,
                audio_stream: None,
                audio_channels: 2,
            }
        }

        pub fn is_native(&self) -> bool {
            true
        }

        pub fn has_surface(&self) -> bool {
            self.window.is_some()
        }

        /// Attach an `ANativeWindow` acquired from Kotlin's `SurfaceView`.
        ///
        /// # Safety
        /// `raw_window` must be either null or a valid retained `ANativeWindow*`.
        pub unsafe fn set_native_window(&mut self, raw_window: *mut c_void) {
            if let Some(prev) = self.window.take() {
                // SAFETY: `prev` was retained via `ANativeWindow_fromSurface`.
                unsafe { ANativeWindow_release(prev.as_ptr()) };
            }
            self.window = NonNull::new(raw_window.cast::<ANativeWindow>());
        }

        pub fn configure_video(&mut self, track: &DemuxTrack) -> Result<(), String> {
            self.release_video();
            let mime = codec_id_to_mime(&track.codec_id)
                .ok_or_else(|| format!("unsupported video codec: {}", track.codec_id))?;
            let c_mime = CString::new(mime).map_err(|_| "invalid mime".to_owned())?;
            let c_key_mime = CString::new("mime").map_err(|_| "invalid key".to_owned())?;
            let c_key_w = CString::new("width").map_err(|_| "invalid key".to_owned())?;
            let c_key_h = CString::new("height").map_err(|_| "invalid key".to_owned())?;
            let c_key_csd0 = CString::new("csd-0").map_err(|_| "invalid key".to_owned())?;

            // SAFETY: Creating a freshly allocated AMediaFormat.
            let fmt = unsafe { AMediaFormat_new() };
            if fmt.is_null() {
                return Err("AMediaFormat_new failed".to_owned());
            }
            // SAFETY: `fmt` is non-null and CStrings are NUL-terminated.
            unsafe { AMediaFormat_setString(fmt, c_key_mime.as_ptr(), c_mime.as_ptr()) };
            // SAFETY: Setting integer width on valid `fmt`.
            unsafe {
                AMediaFormat_setInt32(fmt, c_key_w.as_ptr(), track.width.unwrap_or(1920) as i32)
            };
            // SAFETY: Setting integer height on valid `fmt`.
            unsafe {
                AMediaFormat_setInt32(fmt, c_key_h.as_ptr(), track.height.unwrap_or(1080) as i32)
            };
            if !track.codec_private.is_empty() {
                // SAFETY: `codec_private` slice pointer and length are valid for the call.
                unsafe {
                    AMediaFormat_setBuffer(
                        fmt,
                        c_key_csd0.as_ptr(),
                        track.codec_private.as_ptr().cast::<c_void>(),
                        track.codec_private.len(),
                    );
                }
            }

            // SAFETY: Creating hardware decoder by MIME string.
            let codec = unsafe { AMediaCodec_createDecoderByType(c_mime.as_ptr()) };
            let Some(codec_nn) = NonNull::new(codec) else {
                // SAFETY: Releasing allocated `fmt` on error.
                unsafe { AMediaFormat_delete(fmt) };
                return Err(format!("AMediaCodec_createDecoderByType failed for {mime}"));
            };
            let surface_ptr = self.window.map_or(std::ptr::null_mut(), NonNull::as_ptr);
            // SAFETY: Configuring `codec_nn` with valid `fmt` and optional retained `surface_ptr`.
            let cfg_rc = unsafe {
                AMediaCodec_configure(codec_nn.as_ptr(), fmt, surface_ptr, std::ptr::null_mut(), 0)
            };
            // SAFETY: `fmt` is no longer needed after `AMediaCodec_configure`.
            unsafe { AMediaFormat_delete(fmt) };
            if cfg_rc != 0 {
                // SAFETY: Deleting failed codec instance.
                unsafe { AMediaCodec_delete(codec_nn.as_ptr()) };
                return Err(format!("AMediaCodec_configure failed (rc={cfg_rc})"));
            }
            // SAFETY: Starting configured codec.
            let start_rc = unsafe { AMediaCodec_start(codec_nn.as_ptr()) };
            if start_rc != 0 {
                // SAFETY: Deleting codec that failed to start.
                unsafe { AMediaCodec_delete(codec_nn.as_ptr()) };
                return Err(format!("AMediaCodec_start failed (rc={start_rc})"));
            }
            self.video_codec = Some(codec_nn);
            Ok(())
        }

        pub fn configure_audio(&mut self, track: &DemuxTrack) -> Result<(), String> {
            self.release_audio();
            let mime = codec_id_to_mime(&track.codec_id)
                .ok_or_else(|| format!("unsupported audio codec: {}", track.codec_id))?;
            let sample_rate = track.sample_rate.unwrap_or(48_000) as i32;
            let channels = track.channels.unwrap_or(2).clamp(1, 8) as i32;
            self.audio_channels = channels;

            let c_mime = CString::new(mime).map_err(|_| "invalid mime".to_owned())?;
            let c_key_mime = CString::new("mime").map_err(|_| "invalid key".to_owned())?;
            let c_key_sr = CString::new("sample-rate").map_err(|_| "invalid key".to_owned())?;
            let c_key_ch = CString::new("channel-count").map_err(|_| "invalid key".to_owned())?;
            let c_key_csd0 = CString::new("csd-0").map_err(|_| "invalid key".to_owned())?;

            // SAFETY: Allocating AMediaFormat for audio decoder.
            let fmt = unsafe { AMediaFormat_new() };
            if fmt.is_null() {
                return Err("AMediaFormat_new failed for audio".to_owned());
            }
            // SAFETY: Valid `fmt` and NUL-terminated CStrings.
            unsafe { AMediaFormat_setString(fmt, c_key_mime.as_ptr(), c_mime.as_ptr()) };
            // SAFETY: Setting sample rate on valid `fmt`.
            unsafe { AMediaFormat_setInt32(fmt, c_key_sr.as_ptr(), sample_rate) };
            // SAFETY: Setting channel count on valid `fmt`.
            unsafe { AMediaFormat_setInt32(fmt, c_key_ch.as_ptr(), channels) };
            if !track.codec_private.is_empty() {
                // SAFETY: Valid `codec_private` bytes.
                unsafe {
                    AMediaFormat_setBuffer(
                        fmt,
                        c_key_csd0.as_ptr(),
                        track.codec_private.as_ptr().cast::<c_void>(),
                        track.codec_private.len(),
                    );
                }
            }
            // SAFETY: Creating audio AMediaCodec.
            let codec = unsafe { AMediaCodec_createDecoderByType(c_mime.as_ptr()) };
            let Some(codec_nn) = NonNull::new(codec) else {
                // SAFETY: Releasing `fmt` on error.
                unsafe { AMediaFormat_delete(fmt) };
                return Err(format!(
                    "audio AMediaCodec_createDecoderByType failed for {mime}"
                ));
            };
            // SAFETY: Configuring audio codec without a video surface.
            let cfg_rc = unsafe {
                AMediaCodec_configure(
                    codec_nn.as_ptr(),
                    fmt,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                )
            };
            // SAFETY: Releasing `fmt`.
            unsafe { AMediaFormat_delete(fmt) };
            if cfg_rc != 0 {
                // SAFETY: Deleting failed audio codec.
                unsafe { AMediaCodec_delete(codec_nn.as_ptr()) };
                return Err(format!("audio AMediaCodec_configure failed (rc={cfg_rc})"));
            }
            // SAFETY: Starting audio codec.
            let start_rc = unsafe { AMediaCodec_start(codec_nn.as_ptr()) };
            if start_rc != 0 {
                // SAFETY: Deleting audio codec that failed to start.
                unsafe { AMediaCodec_delete(codec_nn.as_ptr()) };
                return Err(format!("audio AMediaCodec_start failed (rc={start_rc})"));
            }
            self.audio_codec = Some(codec_nn);

            let mut builder: *mut AAudioStreamBuilder = std::ptr::null_mut();
            // SAFETY: Creating AAudioStreamBuilder.
            let b_rc = unsafe { AAudio_createStreamBuilder(&mut builder) };
            if b_rc == 0 && !builder.is_null() {
                // SAFETY: Configuring valid AAudioStreamBuilder.
                unsafe { AAudioStreamBuilder_setSampleRate(builder, sample_rate) };
                // SAFETY: Configuring channel count on valid builder.
                unsafe { AAudioStreamBuilder_setChannelCount(builder, channels) };
                // SAFETY: AAUDIO_FORMAT_PCM_I16 == 1.
                unsafe { AAudioStreamBuilder_setFormat(builder, 1) };
                let mut stream: *mut AAudioStream = std::ptr::null_mut();
                // SAFETY: Opening AAudio stream from configured builder.
                let o_rc = unsafe { AAudioStreamBuilder_openStream(builder, &mut stream) };
                // SAFETY: Releasing builder after openStream.
                unsafe { AAudioStreamBuilder_delete(builder) };
                if o_rc == 0 {
                    self.audio_stream = NonNull::new(stream);
                }
            }
            Ok(())
        }

        pub fn set_playing(&mut self, playing: bool) {
            if let Some(stream) = self.audio_stream {
                if playing {
                    // SAFETY: Starting open AAudioStream.
                    let _ = unsafe { AAudioStream_requestStart(stream.as_ptr()) };
                } else {
                    // SAFETY: Pausing open AAudioStream.
                    let _ = unsafe { AAudioStream_requestPause(stream.as_ptr()) };
                }
            }
        }

        pub fn flush(&mut self) {
            if let Some(vc) = self.video_codec {
                // SAFETY: Flushing live video AMediaCodec.
                let _ = unsafe { AMediaCodec_flush(vc.as_ptr()) };
            }
            if let Some(ac) = self.audio_codec {
                // SAFETY: Flushing live audio AMediaCodec.
                let _ = unsafe { AMediaCodec_flush(ac.as_ptr()) };
            }
            if let Some(stream) = self.audio_stream {
                // SAFETY: Flushing live AAudioStream.
                let _ = unsafe { AAudioStream_requestFlush(stream.as_ptr()) };
            }
        }

        pub fn feed_video(&mut self, pkt: &DemuxPacket, clock: &mut AvSyncClock) {
            let Some(vc) = self.video_codec else {
                return;
            };
            // SAFETY: Dequeuing input buffer with 5ms timeout.
            let idx = unsafe { AMediaCodec_dequeueInputBuffer(vc.as_ptr(), 5_000) };
            if idx >= 0 {
                let mut cap = 0usize;
                // SAFETY: Obtaining input buffer slice for valid dequeued `idx`.
                let ptr =
                    unsafe { AMediaCodec_getInputBuffer(vc.as_ptr(), idx as usize, &mut cap) };
                if !ptr.is_null() && cap >= pkt.data.len() {
                    // SAFETY: `ptr` has at least `pkt.data.len()` writable bytes.
                    unsafe {
                        std::ptr::copy_nonoverlapping(pkt.data.as_ptr(), ptr, pkt.data.len())
                    };
                    // SAFETY: Submitting populated input buffer to decoder.
                    let _ = unsafe {
                        AMediaCodec_queueInputBuffer(
                            vc.as_ptr(),
                            idx as usize,
                            0,
                            pkt.data.len(),
                            pkt.pts_us.max(0) as u64,
                            0,
                        )
                    };
                }
            }
            let mut info = AMediaCodecBufferInfo::default();
            // SAFETY: Polling decoded video frame output buffer.
            let out_idx = unsafe { AMediaCodec_dequeueOutputBuffer(vc.as_ptr(), &mut info, 2_000) };
            if out_idx >= 0 {
                let render = !matches!(
                    clock.classify_video_frame(info.presentation_time_us),
                    FrameAction::Drop
                );
                // SAFETY: Releasing output buffer to attached ANativeWindow (or dropping).
                let _ = unsafe {
                    AMediaCodec_releaseOutputBuffer(vc.as_ptr(), out_idx as usize, render)
                };
            }
        }

        pub fn feed_audio(&mut self, pkt: &DemuxPacket, clock: &mut AvSyncClock) {
            let Some(ac) = self.audio_codec else {
                clock.update_audio_pts(pkt.pts_us);
                return;
            };
            // SAFETY: Dequeuing audio input buffer.
            let idx = unsafe { AMediaCodec_dequeueInputBuffer(ac.as_ptr(), 5_000) };
            if idx >= 0 {
                let mut cap = 0usize;
                // SAFETY: Reading input buffer pointer for valid `idx`.
                let ptr =
                    unsafe { AMediaCodec_getInputBuffer(ac.as_ptr(), idx as usize, &mut cap) };
                if !ptr.is_null() && cap >= pkt.data.len() {
                    // SAFETY: Copying encoded audio packet into decoder buffer.
                    unsafe {
                        std::ptr::copy_nonoverlapping(pkt.data.as_ptr(), ptr, pkt.data.len())
                    };
                    // SAFETY: Queuing audio packet into AMediaCodec.
                    let _ = unsafe {
                        AMediaCodec_queueInputBuffer(
                            ac.as_ptr(),
                            idx as usize,
                            0,
                            pkt.data.len(),
                            pkt.pts_us.max(0) as u64,
                            0,
                        )
                    };
                }
            }
            let mut info = AMediaCodecBufferInfo::default();
            // SAFETY: Dequeuing decoded PCM output buffer.
            let out_idx = unsafe { AMediaCodec_dequeueOutputBuffer(ac.as_ptr(), &mut info, 2_000) };
            if out_idx >= 0 {
                let mut out_size = 0usize;
                // SAFETY: Reading PCM output buffer pointer.
                let out_ptr = unsafe {
                    AMediaCodec_getOutputBuffer(ac.as_ptr(), out_idx as usize, &mut out_size)
                };
                if !out_ptr.is_null()
                    && info.size > 0
                    && let Some(stream) = self.audio_stream
                {
                    let bytes_per_frame = (self.audio_channels * 2).max(2);
                    let frames = info.size / bytes_per_frame;
                    if frames > 0 {
                        // SAFETY: `out_ptr` holds `info.size` valid PCM_I16 bytes.
                        let _ = unsafe {
                            AAudioStream_write(
                                stream.as_ptr(),
                                out_ptr.add(info.offset.max(0) as usize).cast::<c_void>(),
                                frames,
                                20_000_000,
                            )
                        };
                    }
                }
                clock.update_audio_pts(info.presentation_time_us);
                // SAFETY: Releasing decoded audio output buffer.
                let _ = unsafe {
                    AMediaCodec_releaseOutputBuffer(ac.as_ptr(), out_idx as usize, false)
                };
            }
        }

        pub fn release_video(&mut self) {
            if let Some(vc) = self.video_codec.take() {
                // SAFETY: Stopping and deleting live video AMediaCodec.
                let _ = unsafe { AMediaCodec_stop(vc.as_ptr()) };
                // SAFETY: Deleting stopped codec.
                let _ = unsafe { AMediaCodec_delete(vc.as_ptr()) };
            }
        }

        pub fn release_audio(&mut self) {
            if let Some(ac) = self.audio_codec.take() {
                // SAFETY: Stopping live audio AMediaCodec.
                let _ = unsafe { AMediaCodec_stop(ac.as_ptr()) };
                // SAFETY: Deleting stopped codec.
                let _ = unsafe { AMediaCodec_delete(ac.as_ptr()) };
            }
            if let Some(stream) = self.audio_stream.take() {
                // SAFETY: Closing open AAudioStream.
                let _ = unsafe { AAudioStream_close(stream.as_ptr()) };
            }
        }
    }

    impl Drop for NativePipeline {
        fn drop(&mut self) {
            self.release_video();
            self.release_audio();
            // SAFETY: Releasing retained window if any.
            unsafe { self.set_native_window(std::ptr::null_mut()) };
        }
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    use std::ffi::c_void;

    use super::{AvSyncClock, DemuxPacket, DemuxTrack, codec_id_to_mime};

    /// Host Linux deterministic test double for [`NativePipeline`].
    pub struct NativePipeline {
        surface: bool,
        video_configured: bool,
        audio_configured: bool,
    }

    impl Default for NativePipeline {
        fn default() -> Self {
            Self::new()
        }
    }

    impl NativePipeline {
        pub fn new() -> Self {
            Self {
                surface: false,
                video_configured: false,
                audio_configured: false,
            }
        }

        pub fn is_native(&self) -> bool {
            false
        }

        pub fn has_surface(&self) -> bool {
            self.surface
        }

        /// # Safety
        /// Host stub only checks nullity; pointer is never dereferenced.
        pub unsafe fn set_native_window(&mut self, raw_window: *mut c_void) {
            self.surface = !raw_window.is_null();
        }

        pub fn configure_video(&mut self, track: &DemuxTrack) -> Result<(), String> {
            let _ = codec_id_to_mime(&track.codec_id)
                .ok_or_else(|| format!("unsupported video codec: {}", track.codec_id))?;
            self.video_configured = true;
            Ok(())
        }

        pub fn configure_audio(&mut self, track: &DemuxTrack) -> Result<(), String> {
            let _ = codec_id_to_mime(&track.codec_id)
                .ok_or_else(|| format!("unsupported audio codec: {}", track.codec_id))?;
            self.audio_configured = true;
            Ok(())
        }

        pub fn set_playing(&mut self, _playing: bool) {}
        pub fn flush(&mut self) {}

        pub fn feed_video(&mut self, pkt: &DemuxPacket, clock: &mut AvSyncClock) {
            if self.video_configured {
                let _ = clock.classify_video_frame(pkt.pts_us);
            }
        }

        pub fn feed_audio(&mut self, pkt: &DemuxPacket, clock: &mut AvSyncClock) {
            if self.audio_configured {
                clock.update_audio_pts(pkt.pts_us);
            }
        }

        pub fn release_video(&mut self) {
            self.video_configured = false;
        }

        pub fn release_audio(&mut self) {
            self.audio_configured = false;
        }
    }
}

pub use imp::NativePipeline;

#[cfg(target_os = "android")]
pub use imp::ANativeWindow_fromSurface;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn av_sync_clock_classifies_early_on_time_and_late_frames() {
        let mut clock = AvSyncClock::default();
        clock.update_audio_pts(1_000_000);
        assert_eq!(
            clock.classify_video_frame(1_005_000),
            FrameAction::RenderNow
        );
        assert_eq!(
            clock.classify_video_frame(1_050_000),
            FrameAction::WaitUs(50_000)
        );
        assert_eq!(clock.classify_video_frame(900_000), FrameAction::Drop);
        assert_eq!(clock.dropped_frames(), 1);
    }

    #[test]
    fn maps_mkv_and_mp4_codecs_to_android_mimes() {
        assert_eq!(codec_id_to_mime("V_MPEG4/ISO/AVC"), Some("video/avc"));
        assert_eq!(codec_id_to_mime("hvc1"), Some("video/hevc"));
        assert_eq!(codec_id_to_mime("A_OPUS"), Some("audio/opus"));
        assert_eq!(codec_id_to_mime("ec-3"), Some("audio/eac3"));
    }
}
