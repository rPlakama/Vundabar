//! Safe RAII wrappers around Android NDK `AMediaCodec`, `AMediaFormat`,
//! `ANativeWindow` and `AAudio` C APIs (API 26+).
//!
//! Every `unsafe` block is documented with a `SAFETY:` comment and contains a
//! single unsafe operation (workspace Clippy policy). Verified against the NDK
//! headers:
//! - `AMediaCodec_configure/start/stop/flush/...` are API 21.
//! - `AMediaCodec_queueInputBuffer` takes `off_t` (64-bit on arm64/x86_64,
//!   32-bit on armv7/x86); `libc::off_t` matches the NDK ABI on all four.
//! - `AAudio*` stream builder and I/O calls used here are API 26; API 28-only
//!   setters (`setUsage`, `setContentType`, ...) are intentionally not used.
//! - `AMediaExtractor_setDataSourceCustom` is API 28 and is not used; network
//!   streams are demuxed by the pure-Rust demuxers and only decoded via
//!   `AMediaCodec`.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::NonNull;
use std::sync::Arc;

use crate::player::ring::PcmFormat;

pub const AMEDIA_OK: c_int = 0;
pub const AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM: u32 = 4;
pub const AMEDIACODEC_INFO_TRY_AGAIN_LATER: isize = -1;
pub const AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED: isize = -2;
pub const AMEDIACODEC_INFO_OUTPUT_BUFFERS_CHANGED: isize = -3;
pub const AMEDIAFORMAT_KEY_MIME: &CStr = c"mime";
pub const AMEDIAFORMAT_KEY_WIDTH: &CStr = c"width";
pub const AMEDIAFORMAT_KEY_HEIGHT: &CStr = c"height";
pub const AMEDIAFORMAT_KEY_CHANNEL_COUNT: &CStr = c"channel-count";
pub const AMEDIAFORMAT_KEY_SAMPLE_RATE: &CStr = c"sample-rate";
pub const AMEDIAFORMAT_KEY_PCM_ENCODING: &CStr = c"pcm-encoding";

pub const AAUDIO_OK: c_int = 0;
pub const AAUDIO_FORMAT_PCM_FLOAT: c_int = 2;
pub const AAUDIO_DIRECTION_OUTPUT: c_int = 0;
pub const AAUDIO_SHARING_MODE_SHARED: c_int = 1;
pub const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: c_int = 12;
pub const AAUDIO_STREAM_STATE_OPEN: c_int = 2;
pub const AAUDIO_STREAM_STATE_STARTING: c_int = 3;
pub const AAUDIO_STREAM_STATE_STARTED: c_int = 4;
pub const AAUDIO_STREAM_STATE_PAUSING: c_int = 5;
pub const AAUDIO_STREAM_STATE_PAUSED: c_int = 6;
pub const AAUDIO_STREAM_STATE_FLUSHING: c_int = 7;
pub const AAUDIO_STREAM_STATE_FLUSHED: c_int = 8;
pub const AAUDIO_STREAM_STATE_STOPPING: c_int = 9;
pub const AAUDIO_STREAM_STATE_STOPPED: c_int = 10;
pub const AAUDIO_STREAM_STATE_CLOSED: c_int = 12;
pub const AAUDIO_STREAM_STATE_DISCONNECTED: c_int = 13;
pub const AAUDIO_ERROR_INVALID_STATE: c_int = -895;

#[repr(C)]
struct AMediaCodec {
    _private: [u8; 0],
}

#[repr(C)]
struct AMediaFormat {
    _private: [u8; 0],
}

#[repr(C)]
struct ANativeWindow {
    _private: [u8; 0],
}

#[repr(C)]
struct AAudioStream {
    _private: [u8; 0],
}

#[repr(C)]
struct AAudioStreamBuilder {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AMediaCodecBufferInfo {
    pub offset: i32,
    pub size: i32,
    pub presentation_time_us: i64,
    pub flags: u32,
}

#[link(name = "mediandk")]
unsafe extern "C" {
    fn AMediaFormat_new() -> *mut AMediaFormat;
    fn AMediaFormat_delete(format: *mut AMediaFormat) -> c_int;
    fn AMediaFormat_setString(format: *mut AMediaFormat, name: *const c_char, value: *const c_char);
    fn AMediaFormat_setInt32(format: *mut AMediaFormat, name: *const c_char, value: i32);
    fn AMediaFormat_setBuffer(
        format: *mut AMediaFormat,
        name: *const c_char,
        data: *const c_void,
        size: usize,
    );
    fn AMediaFormat_getInt32(format: *mut AMediaFormat, name: *const c_char, out: *mut i32)
    -> bool;

    fn AMediaCodec_createDecoderByType(mime_type: *const c_char) -> *mut AMediaCodec;
    fn AMediaCodec_delete(codec: *mut AMediaCodec) -> c_int;
    fn AMediaCodec_configure(
        codec: *mut AMediaCodec,
        format: *const AMediaFormat,
        surface: *mut ANativeWindow,
        crypto: *mut c_void,
        flags: u32,
    ) -> c_int;
    fn AMediaCodec_start(codec: *mut AMediaCodec) -> c_int;
    fn AMediaCodec_stop(codec: *mut AMediaCodec) -> c_int;
    fn AMediaCodec_flush(codec: *mut AMediaCodec) -> c_int;
    fn AMediaCodec_setOutputSurface(codec: *mut AMediaCodec, surface: *mut ANativeWindow) -> c_int;
    fn AMediaCodec_dequeueInputBuffer(codec: *mut AMediaCodec, timeout_us: i64) -> isize;
    fn AMediaCodec_getInputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        out_size: *mut usize,
    ) -> *mut u8;
    fn AMediaCodec_queueInputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        offset: libc::off_t,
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
        index: usize,
        out_size: *mut usize,
    ) -> *mut u8;
    fn AMediaCodec_releaseOutputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        render: bool,
    ) -> c_int;
    fn AMediaCodec_releaseOutputBufferAtTime(
        codec: *mut AMediaCodec,
        index: usize,
        timestamp_ns: i64,
    ) -> c_int;
    fn AMediaCodec_getOutputFormat(codec: *mut AMediaCodec) -> *mut AMediaFormat;
}

#[link(name = "android")]
unsafe extern "C" {
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut ANativeWindow;
    fn ANativeWindow_release(window: *mut ANativeWindow);
}

#[link(name = "aaudio")]
unsafe extern "C" {
    fn AAudio_createStreamBuilder(builder: *mut *mut AAudioStreamBuilder) -> c_int;
    fn AAudioStreamBuilder_setSampleRate(builder: *mut AAudioStreamBuilder, sample_rate: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut AAudioStreamBuilder, channels: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut AAudioStreamBuilder, format: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: *mut AAudioStreamBuilder, mode: i32);
    fn AAudioStreamBuilder_setSharingMode(builder: *mut AAudioStreamBuilder, mode: i32);
    fn AAudioStreamBuilder_setDirection(builder: *mut AAudioStreamBuilder, direction: i32);
    fn AAudioStreamBuilder_openStream(
        builder: *mut AAudioStreamBuilder,
        stream: *mut *mut AAudioStream,
    ) -> c_int;
    fn AAudioStreamBuilder_delete(builder: *mut AAudioStreamBuilder) -> c_int;
    fn AAudioStream_requestStart(stream: *mut AAudioStream) -> c_int;
    fn AAudioStream_requestPause(stream: *mut AAudioStream) -> c_int;
    fn AAudioStream_requestFlush(stream: *mut AAudioStream) -> c_int;
    fn AAudioStream_requestStop(stream: *mut AAudioStream) -> c_int;
    fn AAudioStream_close(stream: *mut AAudioStream) -> c_int;
    fn AAudioStream_write(
        stream: *mut AAudioStream,
        buffer: *const c_void,
        num_frames: i32,
        timeout_ns: i64,
    ) -> c_int;
    fn AAudioStream_getState(stream: *mut AAudioStream) -> i32;
    fn AAudioStream_waitForStateChange(
        stream: *mut AAudioStream,
        input_state: i32,
        next_state: *mut i32,
        timeout_ns: i64,
    ) -> c_int;
    fn AAudioStream_getFramesPerBurst(stream: *mut AAudioStream) -> i32;
    fn AAudioStream_getSampleRate(stream: *mut AAudioStream) -> i32;
    fn AAudio_convertResultToText(code: i32) -> *const c_char;
}

fn media_error(what: &str, code: c_int) -> String {
    format!("{what} failed (status {code})")
}

fn aaudio_error(what: &str, code: c_int) -> String {
    // SAFETY: AAudio_convertResultToText returns a static NUL-terminated string
    // for any result code (and a fallback string for unknown codes).
    let text = unsafe { AAudio_convertResultToText(code) };
    if text.is_null() {
        return format!("{what} failed ({code})");
    }
    // SAFETY: non-null pointer from AAudio_convertResultToText is a valid
    // NUL-terminated C string valid for the lifetime of the process.
    let message = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned();
    format!("{what} failed ({code}: {message})")
}

/// Acquire a retained `ANativeWindow*` from a JNI `Surface` jobject.
///
/// # Safety
/// `env` must be a valid `JNIEnv*` and `surface` a valid `jobject` (Android
/// `Surface`) for the duration of the call, or null.
pub unsafe fn native_window_from_surface(env: *mut c_void, surface: *mut c_void) -> *mut c_void {
    if surface.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: caller guarantees valid JNIEnv and Surface jobject; the returned
    // window carries a new reference owned by the caller.
    unsafe { ANativeWindow_fromSurface(env, surface).cast::<c_void>() }
}

/// Owned `ANativeWindow*` handle; released on drop.
pub struct SendWindow {
    ptr: *mut ANativeWindow,
}

impl SendWindow {
    /// Take ownership of a fresh `ANativeWindow_fromSurface` reference.
    ///
    /// # Safety
    /// `raw` must be null or a valid retained `ANativeWindow*`; ownership moves
    /// into the returned value.
    pub unsafe fn from_raw(raw: *mut c_void) -> Option<Arc<Self>> {
        if raw.is_null() {
            return None;
        }
        Some(Arc::new(Self {
            ptr: raw.cast::<ANativeWindow>(),
        }))
    }

    #[must_use]
    pub fn as_ptr(&self) -> *mut c_void {
        self.ptr.cast::<c_void>()
    }
}

// SAFETY: ANativeWindow is an opaque thread-safe surface handle; the Android
// NDK allows using a retained ANativeWindow from any thread as long as it is
// not released concurrently, which Arc ownership guarantees.
unsafe impl Send for SendWindow {}
// SAFETY: same rationale as the Send impl.
unsafe impl Sync for SendWindow {}

impl Drop for SendWindow {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` is a retained reference transferred to us; this is
        // the single release and Arc guarantees no other owner uses it after.
        unsafe { ANativeWindow_release(self.ptr) };
    }
}

/// Owned `AMediaFormat*`.
pub struct MediaFormat {
    ptr: NonNull<AMediaFormat>,
}

impl MediaFormat {
    pub fn new() -> Result<Self, String> {
        // SAFETY: no preconditions; allocates a new empty format.
        let ptr = unsafe { AMediaFormat_new() };
        NonNull::new(ptr)
            .map(|ptr| Self { ptr })
            .ok_or_else(|| "AMediaFormat_new returned null".to_owned())
    }

    pub fn set_string(&self, key: &CStr, value: &str) {
        let Ok(value) = CString::new(value) else {
            return;
        };
        // SAFETY: `self.ptr` is a valid live format and both strings are
        // NUL-terminated and outlive the call.
        unsafe { AMediaFormat_setString(self.ptr.as_ptr(), key.as_ptr(), value.as_ptr()) };
    }

    pub fn set_int32(&self, key: &CStr, value: i32) {
        // SAFETY: `self.ptr` is a valid live format and `key` is a valid
        // NUL-terminated string.
        unsafe { AMediaFormat_setInt32(self.ptr.as_ptr(), key.as_ptr(), value) };
    }

    pub fn set_buffer(&self, key: &CStr, data: &[u8]) {
        // SAFETY: `self.ptr` is valid; the API copies `data.len()` bytes from
        // `data` during the call (or returns immediately for empty slices).
        unsafe {
            AMediaFormat_setBuffer(
                self.ptr.as_ptr(),
                key.as_ptr(),
                data.as_ptr().cast::<c_void>(),
                data.len(),
            );
        }
    }

    #[must_use]
    pub fn get_int32(&self, key: &CStr) -> Option<i32> {
        let mut out = 0i32;
        // SAFETY: `self.ptr` is valid and `out` is a valid writable pointer.
        let ok = unsafe { AMediaFormat_getInt32(self.ptr.as_ptr(), key.as_ptr(), &mut out) };
        ok.then_some(out)
    }
}

impl Drop for MediaFormat {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` is exclusively owned and was returned by
        // AMediaFormat_new / AMediaCodec_getOutputFormat.
        unsafe { AMediaFormat_delete(self.ptr.as_ptr()) };
    }
}

/// A dequeued output buffer descriptor.
#[derive(Debug, Clone, Copy)]
pub struct OutputBuffer {
    pub index: usize,
    pub info: AMediaCodecBufferInfo,
}

/// Result of `dequeue_output`.
pub enum OutputEvent {
    Buffer(OutputBuffer),
    FormatChanged,
    TryAgain,
}

/// Owned synchronous `AMediaCodec` decoder.
pub struct MediaCodec {
    ptr: NonNull<AMediaCodec>,
    started: bool,
}

impl MediaCodec {
    pub fn create_decoder(mime: &CStr) -> Result<Self, String> {
        // SAFETY: `mime` is a valid NUL-terminated string naming a decoder.
        let ptr = unsafe { AMediaCodec_createDecoderByType(mime.as_ptr()) };
        NonNull::new(ptr)
            .map(|ptr| Self {
                ptr,
                started: false,
            })
            .ok_or_else(|| format!("no decoder available for {}", mime.to_string_lossy()))
    }

    pub fn configure(&mut self, format: &MediaFormat, surface: *mut c_void) -> Result<(), String> {
        // SAFETY: `self.ptr` and `format.ptr` are valid live objects; `surface`
        // is null or a retained ANativeWindow pointer that outlives the codec.
        let status = unsafe {
            AMediaCodec_configure(
                self.ptr.as_ptr(),
                format.ptr.as_ptr(),
                surface.cast::<ANativeWindow>(),
                std::ptr::null_mut(),
                0,
            )
        };
        if status != AMEDIA_OK {
            return Err(media_error("AMediaCodec_configure", status));
        }
        Ok(())
    }

    pub fn start(&mut self) -> Result<(), String> {
        if self.started {
            return Ok(());
        }
        // SAFETY: `self.ptr` is a valid configured codec.
        let status = unsafe { AMediaCodec_start(self.ptr.as_ptr()) };
        if status != AMEDIA_OK {
            return Err(media_error("AMediaCodec_start", status));
        }
        self.started = true;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), String> {
        // SAFETY: `self.ptr` is a valid started codec. In synchronous mode,
        // `AMediaCodec_flush` returns the codec to a usable flushed state
        // without calling `start()` again (calling `start()` fails on older drivers).
        let status = unsafe { AMediaCodec_flush(self.ptr.as_ptr()) };
        if status != AMEDIA_OK {
            return Err(media_error("AMediaCodec_flush", status));
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        if !self.started {
            return;
        }
        // SAFETY: `self.ptr` is a valid started codec; stop is idempotent
        // enough for our lifecycle (called once before drop).
        let _ = unsafe { AMediaCodec_stop(self.ptr.as_ptr()) };
        self.started = false;
    }

    pub fn set_output_surface(&mut self, surface: *mut c_void) -> Result<(), String> {
        // SAFETY: `self.ptr` is valid; `surface` is null or a retained window
        // pointer owned by the caller for the codec's lifetime.
        let status = unsafe {
            AMediaCodec_setOutputSurface(self.ptr.as_ptr(), surface.cast::<ANativeWindow>())
        };
        if status != AMEDIA_OK {
            return Err(media_error("AMediaCodec_setOutputSurface", status));
        }
        Ok(())
    }

    /// Dequeue an input buffer index; `None` on timeout or transient failure.
    pub fn dequeue_input(&mut self, timeout_us: i64) -> Option<usize> {
        // SAFETY: `self.ptr` is a valid started codec.
        let index = unsafe { AMediaCodec_dequeueInputBuffer(self.ptr.as_ptr(), timeout_us) };
        usize::try_from(index).ok()
    }

    /// Copy `data` into input buffer `index` and submit it to the codec.
    pub fn queue_input(
        &mut self,
        index: usize,
        data: &[u8],
        pts_us: i64,
        flags: u32,
    ) -> Result<(), String> {
        let mut capacity = 0usize;
        // SAFETY: `self.ptr` is valid and `index` was returned by
        // dequeue_input and not yet queued.
        let ptr = unsafe { AMediaCodec_getInputBuffer(self.ptr.as_ptr(), index, &mut capacity) };
        if ptr.is_null() {
            // Return the dequeued input buffer so its slot does not leak.
            // SAFETY: `self.ptr` is valid and `index` is currently dequeued.
            let _ = unsafe { AMediaCodec_queueInputBuffer(self.ptr.as_ptr(), index, 0, 0, 0, 0) };
            return Err("AMediaCodec_getInputBuffer returned null".to_owned());
        }
        if data.len() > capacity {
            // Return the dequeued input buffer so its slot does not leak.
            // SAFETY: `self.ptr` is valid and `index` is currently dequeued.
            let _ = unsafe { AMediaCodec_queueInputBuffer(self.ptr.as_ptr(), index, 0, 0, 0, 0) };
            return Err(format!(
                "input packet ({} bytes) exceeds codec buffer capacity ({capacity})",
                data.len()
            ));
        }
        if !data.is_empty() {
            // SAFETY: `ptr` points to `capacity >= data.len()` writable bytes
            // owned by the codec until queueInputBuffer; ranges do not overlap.
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len()) };
        }
        // SAFETY: `self.ptr` is valid, `index` is a dequeued input buffer, and
        // the offset/size fit the buffer; `libc::off_t` matches the NDK ABI.
        let status = unsafe {
            AMediaCodec_queueInputBuffer(
                self.ptr.as_ptr(),
                index,
                0,
                data.len(),
                u64::try_from(pts_us.max(0)).unwrap_or(0),
                flags,
            )
        };
        if status != AMEDIA_OK {
            return Err(media_error("AMediaCodec_queueInputBuffer", status));
        }
        Ok(())
    }

    pub fn dequeue_output(&mut self, timeout_us: i64) -> Result<OutputEvent, String> {
        let mut info = AMediaCodecBufferInfo::default();
        // SAFETY: `self.ptr` is valid and `info` is a valid writable struct.
        let index =
            unsafe { AMediaCodec_dequeueOutputBuffer(self.ptr.as_ptr(), &mut info, timeout_us) };
        if index >= 0 {
            return Ok(OutputEvent::Buffer(OutputBuffer {
                index: index as usize,
                info,
            }));
        }
        match index {
            AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED => Ok(OutputEvent::FormatChanged),
            AMEDIACODEC_INFO_OUTPUT_BUFFERS_CHANGED => Ok(OutputEvent::TryAgain),
            AMEDIACODEC_INFO_TRY_AGAIN_LATER => Ok(OutputEvent::TryAgain),
            other => Err(format!(
                "AMediaCodec_dequeueOutputBuffer failed (status {other})"
            )),
        }
    }

    /// Borrow the payload of output buffer `index` for the duration of `f`.
    pub fn with_output_slice<R>(
        &self,
        index: usize,
        offset: usize,
        size: usize,
        f: impl FnOnce(&[u8]) -> R,
    ) -> Result<R, String> {
        let mut capacity = 0usize;
        // SAFETY: `self.ptr` is valid and `index` is a dequeued output buffer.
        let ptr = unsafe { AMediaCodec_getOutputBuffer(self.ptr.as_ptr(), index, &mut capacity) };
        if ptr.is_null() {
            return Err("AMediaCodec_getOutputBuffer returned null".to_owned());
        }
        let end = offset
            .checked_add(size)
            .ok_or_else(|| "output buffer range overflow".to_owned())?;
        if end > capacity {
            return Err(format!(
                "output buffer range {offset}..{end} exceeds capacity {capacity}"
            ));
        }
        // SAFETY: offset is within the buffer allocation returned by the codec.
        let start = unsafe { ptr.add(offset) };
        // SAFETY: `start..start+size` is valid readable codec-owned memory
        // that remains live until releaseOutputBuffer and is not mutated here.
        let slice = unsafe { std::slice::from_raw_parts(start, size) };
        Ok(f(slice))
    }

    pub fn release_output(&mut self, index: usize, render: bool) -> Result<(), String> {
        // SAFETY: `self.ptr` is valid and `index` is a dequeued output buffer.
        let status = unsafe { AMediaCodec_releaseOutputBuffer(self.ptr.as_ptr(), index, render) };
        if status != AMEDIA_OK {
            return Err(media_error("AMediaCodec_releaseOutputBuffer", status));
        }
        Ok(())
    }

    pub fn release_output_at_time(
        &mut self,
        index: usize,
        timestamp_ns: i64,
    ) -> Result<(), String> {
        // SAFETY: `self.ptr` is valid and `index` is a dequeued output buffer;
        // the surface was configured with `releaseOutputBufferAtTime` support.
        let status = unsafe {
            AMediaCodec_releaseOutputBufferAtTime(self.ptr.as_ptr(), index, timestamp_ns)
        };
        if status != AMEDIA_OK {
            return Err(media_error("AMediaCodec_releaseOutputBufferAtTime", status));
        }
        Ok(())
    }

    pub fn output_format(&mut self) -> Result<MediaFormat, String> {
        // SAFETY: `self.ptr` is a valid codec.
        let ptr = unsafe { AMediaCodec_getOutputFormat(self.ptr.as_ptr()) };
        NonNull::new(ptr)
            .map(|ptr| MediaFormat { ptr })
            .ok_or_else(|| "AMediaCodec_getOutputFormat returned null".to_owned())
    }
}

// SAFETY: `MediaCodec` is exclusively owned; the decode worker creates, uses
// and drops it on a single thread. The raw pointer is never shared concurrently.
unsafe impl Send for MediaCodec {}

impl Drop for MediaCodec {
    fn drop(&mut self) {
        self.stop();
        // SAFETY: `self.ptr` is exclusively owned and was returned by
        // AMediaCodec_createDecoderByType.
        unsafe { AMediaCodec_delete(self.ptr.as_ptr()) };
    }
}

/// Owned AAudio output stream configured for float PCM.
pub struct AaudioStream {
    ptr: NonNull<AAudioStream>,
    requested: PcmFormat,
    frames_per_burst: i32,
}

impl AaudioStream {
    pub fn open(format: PcmFormat) -> Result<Self, String> {
        let mut builder: *mut AAudioStreamBuilder = std::ptr::null_mut();
        // SAFETY: `builder` is a valid out-pointer.
        let status = unsafe { AAudio_createStreamBuilder(&mut builder) };
        if status != AAUDIO_OK || builder.is_null() {
            return Err(aaudio_error("AAudio_createStreamBuilder", status));
        }
        // SAFETY: `builder` is a valid builder owned by us until deleted.
        unsafe { AAudioStreamBuilder_setSampleRate(builder, format.sample_rate as i32) };
        // SAFETY: `builder` is valid and channels is 1..=8.
        unsafe { AAudioStreamBuilder_setChannelCount(builder, i32::from(format.channels)) };
        // SAFETY: `builder` is valid; float PCM is supported since API 26.
        unsafe { AAudioStreamBuilder_setFormat(builder, AAUDIO_FORMAT_PCM_FLOAT) };
        // SAFETY: `builder` is valid; LOW_LATENCY is an API 26 performance mode.
        unsafe {
            AAudioStreamBuilder_setPerformanceMode(builder, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY)
        };
        // SAFETY: `builder` is valid; SHARED is the default sharing mode.
        unsafe { AAudioStreamBuilder_setSharingMode(builder, AAUDIO_SHARING_MODE_SHARED) };
        // SAFETY: `builder` is valid; OUTPUT is the default direction.
        unsafe { AAudioStreamBuilder_setDirection(builder, AAUDIO_DIRECTION_OUTPUT) };
        let mut stream: *mut AAudioStream = std::ptr::null_mut();
        // SAFETY: `builder` is valid and `stream` is a valid out-pointer.
        let status = unsafe { AAudioStreamBuilder_openStream(builder, &mut stream) };
        // SAFETY: `builder` is owned by us and no longer needed; delete is
        // required regardless of openStream success.
        unsafe { AAudioStreamBuilder_delete(builder) };
        if status != AAUDIO_OK || stream.is_null() {
            return Err(aaudio_error("AAudioStreamBuilder_openStream", status));
        }
        let Some(ptr) = NonNull::new(stream) else {
            return Err("AAudio returned a null stream".to_owned());
        };
        // SAFETY: `ptr` is a valid open stream.
        let frames_per_burst = unsafe { AAudioStream_getFramesPerBurst(ptr.as_ptr()) }.max(1);
        // SAFETY: `ptr` is a valid open stream.
        let actual_rate = unsafe { AAudioStream_getSampleRate(ptr.as_ptr()) };
        if actual_rate > 0 && actual_rate as u32 != format.sample_rate {
            // Shared-mode streams normally honour the requested rate; if not,
            // clocking the ring at the stream rate keeps A/V sync correct.
            let mut adjusted = format;
            adjusted.sample_rate = actual_rate as u32;
            return Ok(Self {
                ptr,
                requested: adjusted,
                frames_per_burst,
            });
        }
        Ok(Self {
            ptr,
            requested: format,
            frames_per_burst,
        })
    }

    #[must_use]
    pub fn format(&self) -> PcmFormat {
        self.requested
    }

    #[must_use]
    pub fn frames_per_burst(&self) -> i32 {
        self.frames_per_burst
    }

    /// Estimated output latency in frames (two bursts) used to report the
    /// audible position instead of the submitted position.
    #[must_use]
    pub fn latency_frames(&self) -> i64 {
        i64::from(self.frames_per_burst) * 2
    }

    #[must_use]
    pub fn state(&self) -> i32 {
        // SAFETY: `self.ptr` is a valid open stream.
        unsafe { AAudioStream_getState(self.ptr.as_ptr()) }
    }

    /// Wait until the stream leaves `current_state` or the timeout expires.
    #[must_use]
    pub fn wait_state_change(&self, current_state: i32, timeout_ns: i64) -> i32 {
        let mut next_state = current_state;
        // SAFETY: `self.ptr` is valid and `next_state` is a valid out-pointer.
        let _ = unsafe {
            AAudioStream_waitForStateChange(
                self.ptr.as_ptr(),
                current_state,
                &mut next_state,
                timeout_ns,
            )
        };
        next_state
    }

    /// Poll/wait until `target` state is reached (bounded).
    #[must_use]
    pub fn wait_until(&self, target: i32, timeout_ms: i64) -> bool {
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms.max(0) as u64);
        loop {
            let state = self.state();
            if state == target {
                return true;
            }
            if matches!(
                state,
                AAUDIO_STREAM_STATE_CLOSED | AAUDIO_STREAM_STATE_STOPPED | AAUDIO_STREAM_STATE_OPEN
            ) && target != AAUDIO_STREAM_STATE_OPEN
            {
                return false;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            let remaining_ns = i64::try_from((deadline - now).as_nanos()).unwrap_or(0);
            let _ = self.wait_state_change(state, remaining_ns);
        }
    }

    pub fn start(&self) -> Result<(), String> {
        // SAFETY: `self.ptr` is a valid open stream.
        let status = unsafe { AAudioStream_requestStart(self.ptr.as_ptr()) };
        if status != AAUDIO_OK {
            return Err(aaudio_error("AAudioStream_requestStart", status));
        }
        Ok(())
    }

    pub fn pause(&self) -> Result<(), String> {
        // SAFETY: `self.ptr` is a valid open stream.
        let status = unsafe { AAudioStream_requestPause(self.ptr.as_ptr()) };
        if status != AAUDIO_OK {
            return Err(aaudio_error("AAudioStream_requestPause", status));
        }
        Ok(())
    }

    pub fn flush(&self) -> Result<(), String> {
        // Flush is only valid in OPEN, PAUSED, STOPPED or FLUSHED states.
        // Wait through transitional states (STARTING/PAUSING/FLUSHING/STOPPING)
        // and pause if STARTED so rapid pause/seek/track-switch cannot fail with
        // AAUDIO_ERROR_INVALID_STATE (-895).
        let mut state = self.state();
        match state {
            AAUDIO_STREAM_STATE_OPEN | AAUDIO_STREAM_STATE_FLUSHED => return Ok(()),
            AAUDIO_STREAM_STATE_FLUSHING => {
                let _ = self.wait_until(AAUDIO_STREAM_STATE_FLUSHED, 100);
                return Ok(());
            }
            AAUDIO_STREAM_STATE_STARTING => {
                let _ = self.wait_until(AAUDIO_STREAM_STATE_STARTED, 100);
                state = self.state();
            }
            AAUDIO_STREAM_STATE_PAUSING => {
                let _ = self.wait_until(AAUDIO_STREAM_STATE_PAUSED, 100);
                state = self.state();
            }
            AAUDIO_STREAM_STATE_STOPPING => {
                let _ = self.wait_until(AAUDIO_STREAM_STATE_STOPPED, 100);
                state = self.state();
            }
            AAUDIO_STREAM_STATE_CLOSED | AAUDIO_STREAM_STATE_DISCONNECTED => {
                return Err(aaudio_error(
                    "AAudioStream_requestFlush",
                    AAUDIO_ERROR_INVALID_STATE,
                ));
            }
            _ => {}
        }
        if state == AAUDIO_STREAM_STATE_STARTED {
            let _ = self.pause();
            let _ = self.wait_until(AAUDIO_STREAM_STATE_PAUSED, 100);
            state = self.state();
        }
        if matches!(
            state,
            AAUDIO_STREAM_STATE_OPEN | AAUDIO_STREAM_STATE_FLUSHED
        ) {
            return Ok(());
        }
        // SAFETY: `self.ptr` is a valid open stream transitioned to a flushable state.
        let status = unsafe { AAudioStream_requestFlush(self.ptr.as_ptr()) };
        if status == AAUDIO_ERROR_INVALID_STATE {
            let now_state = self.state();
            if matches!(
                now_state,
                AAUDIO_STREAM_STATE_OPEN
                    | AAUDIO_STREAM_STATE_FLUSHED
                    | AAUDIO_STREAM_STATE_FLUSHING
                    | AAUDIO_STREAM_STATE_PAUSED
                    | AAUDIO_STREAM_STATE_STOPPED
            ) {
                if now_state == AAUDIO_STREAM_STATE_FLUSHING {
                    let _ = self.wait_until(AAUDIO_STREAM_STATE_FLUSHED, 100);
                }
                return Ok(());
            }
        }
        if status != AAUDIO_OK {
            return Err(aaudio_error("AAudioStream_requestFlush", status));
        }
        if !self.wait_until(AAUDIO_STREAM_STATE_FLUSHED, 100) {
            // Some devices transition straight back to PAUSED/OPEN; treat as
            // flushed if the stream is no longer playing.
            let after = self.state();
            if after == AAUDIO_STREAM_STATE_STARTED {
                return Err("AAudio stream did not flush".to_owned());
            }
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        // SAFETY: `self.ptr` is a valid open stream.
        let status = unsafe { AAudioStream_requestStop(self.ptr.as_ptr()) };
        if status != AAUDIO_OK {
            return Err(aaudio_error("AAudioStream_requestStop", status));
        }
        let _ = self.wait_until(AAUDIO_STREAM_STATE_STOPPED, 150);
        Ok(())
    }

    /// Write interleaved float samples, returning frames accepted.
    pub fn write(&self, samples: &[f32], timeout_ns: i64) -> Result<usize, String> {
        let channels = usize::from(self.requested.channels).max(1);
        if samples.is_empty() || samples.len() % channels != 0 {
            return Err("AAudio write requires a whole number of frames".to_owned());
        }
        let frames = i32::try_from(samples.len() / channels)
            .map_err(|_| "AAudio write frame count overflow".to_owned())?;
        // SAFETY: `self.ptr` is valid and `samples` provides `frames*channels`
        // readable floats for the duration of the blocking write call.
        let written = unsafe {
            AAudioStream_write(
                self.ptr.as_ptr(),
                samples.as_ptr().cast::<c_void>(),
                frames,
                timeout_ns,
            )
        };
        if written < 0 {
            return Err(aaudio_error("AAudioStream_write", written));
        }
        Ok(written as usize)
    }
}

// SAFETY: `AaudioStream` is exclusively owned by the output worker thread that
// created it; the raw pointer is never shared concurrently.
unsafe impl Send for AaudioStream {}

impl Drop for AaudioStream {
    fn drop(&mut self) {
        let _ = self.stop();
        // SAFETY: `self.ptr` is exclusively owned and was returned by
        // AAudioStreamBuilder_openStream; close releases it.
        unsafe { AAudioStream_close(self.ptr.as_ptr()) };
    }
}
