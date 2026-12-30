//! Linux-specific streaming I/O hints and socket low-latency tuning.
//!
//! Probes kernel capabilities once via `uname(2)` and caches per-filesystem
//! `RWF_DONTCACHE` rejections keyed by `st_dev` so unsupported filesystems
//! (tmpfs, sshfs, older kernels) fall back seamlessly to buffered `pread(2)`.

#[cfg(not(target_os = "linux"))]
compile_error!("linux_io requires Linux (x86_64-linux)");

use std::collections::HashSet;
use std::os::fd::{AsRawFd as _, RawFd};
use std::sync::OnceLock;

use parking_lot::Mutex;

use super::stream_io::ReadHint;

/// Linux 6.14+ `include/uapi/linux/fs.h` flag for `preadv2(2)` that avoids
/// polluting the page cache for large sequential media reads. Defined locally
/// for compatibility with older `libc` crate exports.
const RWF_DONTCACHE: libc::c_int = 0x80;

/// Cap unsent TCP buffer depth to reduce playback seek/bufferbloat latency.
const TCP_NOTSENT_LOWAT_BYTES: libc::c_int = 65_536;

/// Listen backlog queue length hint for TCP Fast Open.
const TCP_FASTOPEN_QLEN: libc::c_int = 256;

/// Maximum initial readahead window issued via `POSIX_FADV_WILLNEED`.
const WILLNEED_CAP_BYTES: u64 = 1024 * 1024;

/// Cached Linux kernel I/O and TCP capability flags.
#[derive(Debug, Clone, Copy)]
pub struct LinuxIoCaps {
    pub rwf_dontcache: bool,
    pub tcp_notsent_lowat: bool,
    pub tcp_fastopen: bool,
}

static CAPS: OnceLock<LinuxIoCaps> = OnceLock::new();
static UNSUPPORTED_DONTCACHE_DEVS: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();

fn unsupported_devs() -> &'static Mutex<HashSet<u64>> {
    UNSUPPORTED_DONTCACHE_DEVS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn parse_kernel_major_minor(release: &str) -> Option<(u32, u32)> {
    let mut parts = release.split(['.', '-', '_', '+']);
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}

fn kernel_version() -> Option<(u32, u32)> {
    let mut uts = std::mem::MaybeUninit::<libc::utsname>::zeroed();
    // SAFETY: `uts` points to writable memory of exact size `sizeof(utsname)`.
    let rc = unsafe { libc::uname(uts.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: `uname` returned 0, so `uts` is fully initialized by the kernel.
    let uts = unsafe { uts.assume_init() };
    // SAFETY: `uts.release` is a NUL-terminated C string populated by `uname`.
    let release = unsafe { std::ffi::CStr::from_ptr(uts.release.as_ptr()) };
    parse_kernel_major_minor(release.to_str().ok()?)
}

fn detect_caps() -> LinuxIoCaps {
    let version = kernel_version().unwrap_or((0, 0));
    LinuxIoCaps {
        rwf_dontcache: version >= (6, 14),
        tcp_notsent_lowat: version >= (3, 12),
        tcp_fastopen: version >= (3, 7),
    }
}

/// Return cached Linux I/O capabilities detected from the running kernel.
#[must_use]
pub fn caps() -> LinuxIoCaps {
    *CAPS.get_or_init(detect_caps)
}

fn set_tcp_int_opt(fd: RawFd, opt: libc::c_int, value: libc::c_int) -> std::io::Result<()> {
    let optlen = libc::socklen_t::try_from(std::mem::size_of::<libc::c_int>())
        .map_err(|_| std::io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: `fd` is a borrowed live TCP socket descriptor; `value` is a valid
    // initialized `c_int` of `optlen` bytes alive for the duration of the call.
    let rc = unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            opt,
            (&raw const value).cast::<libc::c_void>(),
            optlen,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Tune an accepted TCP connection for low-latency media streaming.
pub fn apply_tcp_low_latency(stream: &tokio::net::TcpStream) {
    if let Err(err) = stream.set_nodelay(true) {
        tracing::debug!(error = %err, "TCP_NODELAY failed");
    }
    if caps().tcp_notsent_lowat
        && let Err(err) = set_tcp_int_opt(
            stream.as_raw_fd(),
            libc::TCP_NOTSENT_LOWAT,
            TCP_NOTSENT_LOWAT_BYTES,
        )
    {
        tracing::debug!(error = %err, "TCP_NOTSENT_LOWAT failed");
    }
}

/// Best-effort enable TCP Fast Open on a listening socket.
pub fn apply_listener_fastopen(listener: &tokio::net::TcpListener) {
    if caps().tcp_fastopen
        && let Err(err) =
            set_tcp_int_opt(listener.as_raw_fd(), libc::TCP_FASTOPEN, TCP_FASTOPEN_QLEN)
    {
        tracing::debug!(error = %err, "TCP_FASTOPEN failed");
    }
}

fn fadvise(fd: RawFd, offset: u64, len: u64, advice: libc::c_int) {
    let Ok(off) = i64::try_from(offset) else {
        return;
    };
    let adv_len = i64::try_from(len).unwrap_or(0);
    // SAFETY: `fd` is a live open file descriptor borrowed from `File`;
    // `posix_fadvise` only provides kernel readahead hints.
    let _ = unsafe { libc::posix_fadvise(fd, off, adv_len, advice) };
}

/// Issue best-effort `posix_fadvise(2)` hints matching the access pattern.
pub fn advise_range(file: &std::fs::File, start: u64, len: u64, hint: ReadHint) {
    let fd = file.as_raw_fd();
    match hint {
        ReadHint::Probe {
            start: p_start,
            len: p_len,
        } => {
            fadvise(fd, p_start, p_len, libc::POSIX_FADV_RANDOM);
        }
        ReadHint::Sequential {
            start: s_start,
            len: s_len,
        } => {
            fadvise(fd, s_start, s_len, libc::POSIX_FADV_SEQUENTIAL);
            let willneed_len = s_len.min(WILLNEED_CAP_BYTES);
            if willneed_len > 0 {
                fadvise(fd, s_start, willneed_len, libc::POSIX_FADV_WILLNEED);
            }
        }
        ReadHint::BulkDownload => {
            fadvise(fd, start, len, libc::POSIX_FADV_SEQUENTIAL);
        }
    }
}

/// Return whether uncached `RWF_DONTCACHE` reads may be attempted for `dev_t`.
#[must_use]
pub fn pread_dontcache_available(dev_t: u64) -> bool {
    if !caps().rwf_dontcache {
        return false;
    }
    !unsupported_devs().lock().contains(&dev_t)
}

fn mark_dontcache_unsupported(dev_t: u64) {
    let _ = unsupported_devs().lock().insert(dev_t);
}

fn is_dontcache_unsupported_err(raw_os_error: Option<i32>) -> bool {
    matches!(
        raw_os_error,
        Some(libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS)
    )
}

fn pread_fallback(fd: RawFd, off: i64, buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        // SAFETY: `fd` is a valid borrowed descriptor and `buf` is an exclusive
        // writable slice valid for the duration of the synchronous `pread` call.
        let n = unsafe { libc::pread(fd, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len(), off) };
        if n >= 0 {
            return usize::try_from(n).map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid pread byte count")
            });
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

/// Read at `offset` preferring `preadv2(..., RWF_DONTCACHE)` when supported on
/// `dev_t` so large sequential streams do not evict SQLite/probe page cache.
/// Never call this for `ReadHint::Probe` ranges (e.g. MP4 `moov` / MKV Cues).
pub fn read_at_uncached(
    file: &std::fs::File,
    dev_t: u64,
    offset: u64,
    buf: &mut [u8],
) -> std::io::Result<usize> {
    if buf.is_empty() {
        return Ok(0);
    }
    let off = i64::try_from(offset).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "file offset overflows off_t",
        )
    })?;
    let fd = file.as_raw_fd();
    if pread_dontcache_available(dev_t) {
        loop {
            let iov = libc::iovec {
                iov_base: buf.as_mut_ptr().cast::<libc::c_void>(),
                iov_len: buf.len(),
            };
            // SAFETY: `fd` is a valid borrowed descriptor and `iov` describes
            // the exclusive writable slice `buf` for this synchronous call.
            let n = unsafe { libc::preadv2(fd, &raw const iov, 1, off, RWF_DONTCACHE) };
            if n >= 0 {
                return usize::try_from(n).map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid preadv2 byte count",
                    )
                });
            }
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if is_dontcache_unsupported_err(err.raw_os_error()) {
                mark_dontcache_unsupported(dev_t);
                break;
            }
            return Err(err);
        }
    }
    pread_fallback(fd, off, buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kernel_release_strings() {
        assert_eq!(parse_kernel_major_minor("6.14.2-arch1-1"), Some((6, 14)));
        assert_eq!(parse_kernel_major_minor("7.3.0"), Some((7, 3)));
        assert_eq!(parse_kernel_major_minor("5.15+custom"), Some((5, 15)));
        assert_eq!(parse_kernel_major_minor("invalid"), None);
    }

    #[test]
    fn caches_unsupported_dontcache_devices() {
        let synthetic_dev = u64::MAX - 42;
        mark_dontcache_unsupported(synthetic_dev);
        assert!(!pread_dontcache_available(synthetic_dev));
    }

    #[test]
    fn read_at_uncached_reads_expected_bytes() {
        let mut temp = match tempfile::tempfile() {
            Ok(f) => f,
            Err(_) => return,
        };
        use std::io::Write as _;
        if temp.write_all(b"vundabar-stream-io").is_err() {
            return;
        }
        let mut buf = [0u8; 6];
        let n = read_at_uncached(&temp, u64::MAX - 43, 9, &mut buf).ok();
        assert_eq!(n, Some(6));
        assert_eq!(&buf, b"stream");
    }
}
