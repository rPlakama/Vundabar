//! Linux `io_uring` batched read-only I/O (`openat`/`read`/`statx`) with
//! automatic fallback to `pread`/`symlink_metadata` when `io_uring` is
//! unavailable (e.g., restricted seccomp/container environments).
//!
//! Every operation is strictly read-only (`O_RDONLY | O_CLOEXEC`, `AT_SYMLINK_NOFOLLOW`).
//! Buffers are allocated once in [`UringBatchReader`] and reused across batches
//! to keep peak RSS strictly bounded.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

/// Default header read size per file (256 KiB covers >95% of MKV/MP4 headers).
pub const DEFAULT_HEADER_BYTES: usize = 256 * 1024;
/// Default ring depth (submissions in flight per batch).
pub const DEFAULT_URING_DEPTH: u32 = 64;
/// Hard cap on ring depth to bound memory usage.
const MAX_URING_DEPTH: u32 = 256;

/// Metadata returned by [`statx_batch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatxMeta {
    pub size: i64,
    pub mtime_ns: i64,
    pub inode: i64,
    pub is_regular: bool,
}

/// Header bytes + file size returned by [`UringBatchReader::read_headers_batch`].
#[derive(Debug, Clone)]
pub struct HeaderRead {
    pub file_size: i64,
    pub head: Vec<u8>,
}

/// Resolve effective `io_uring` queue depth (`VUNDABAR_URING_DEPTH` or default 64).
#[must_use]
pub fn uring_depth() -> u32 {
    if let Ok(raw) = std::env::var("VUNDABAR_URING_DEPTH")
        && let Ok(v) = raw.trim().parse::<u32>()
    {
        return v.clamp(8, MAX_URING_DEPTH);
    }
    DEFAULT_URING_DEPTH
}

/// Runtime capability check for Linux `io_uring` (cached once per process).
#[must_use]
pub fn is_uring_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            io_uring::IoUring::new(8).is_ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    })
}

/// Batched header reader backed by Linux `io_uring` when available, with a
/// reusable buffer pool and transparent `pread` fallback.
pub struct UringBatchReader {
    #[cfg(target_os = "linux")]
    ring: Option<io_uring::IoUring>,
    depth: usize,
    head_len: usize,
    buffers: Vec<Vec<u8>>,
}

impl UringBatchReader {
    /// Create a new batched reader with `depth` slots of `head_len` bytes each.
    #[must_use]
    pub fn new(depth: u32, head_len: usize) -> Self {
        let clamped_depth = depth.clamp(4, MAX_URING_DEPTH);
        let head_len = head_len.clamp(4096, 1024 * 1024);
        #[cfg(target_os = "linux")]
        let ring = if is_uring_available() {
            io_uring::IoUring::new(clamped_depth).ok()
        } else {
            None
        };
        let depth_usize = clamped_depth as usize;
        let buffers = (0..depth_usize).map(|_| vec![0u8; head_len]).collect();
        Self {
            #[cfg(target_os = "linux")]
            ring,
            depth: depth_usize,
            head_len,
            buffers,
        }
    }

    /// Whether this reader is actively using `io_uring`.
    #[must_use]
    pub fn using_uring(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.ring.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// Read up to `head_len` bytes from each path in `paths` (read-only).
    /// Results are returned in the exact input order.
    pub fn read_headers_batch(&mut self, paths: &[&Path]) -> Vec<io::Result<HeaderRead>> {
        if paths.is_empty() {
            return Vec::new();
        }
        #[cfg(target_os = "linux")]
        if self.ring.is_some() {
            return self.read_headers_uring(paths);
        }
        self.read_headers_pread(paths)
    }

    fn read_headers_pread(&mut self, paths: &[&Path]) -> Vec<io::Result<HeaderRead>> {
        let mut out = Vec::with_capacity(paths.len());
        let buf = &mut self.buffers[0];
        for path in paths {
            out.push(read_header_sync(path, buf));
        }
        out
    }

    #[cfg(target_os = "linux")]
    fn read_headers_uring(&mut self, paths: &[&Path]) -> Vec<io::Result<HeaderRead>> {
        use io_uring::{opcode, types};

        let mut results: Vec<io::Result<HeaderRead>> = (0..paths.len())
            .map(|_| Err(io::Error::other("pending")))
            .collect();

        for chunk_start in (0..paths.len()).step_by(self.depth) {
            let chunk_end = (chunk_start + self.depth).min(paths.len());
            let chunk = &paths[chunk_start..chunk_end];
            let count = chunk.len();

            // Open files read-only; keep Files alive until CQEs complete so FDs stay valid.
            let mut open_files: Vec<Option<(File, i64)>> = Vec::with_capacity(count);
            for (slot, path) in chunk.iter().enumerate() {
                match File::open(path) {
                    Ok(file) => match file.metadata() {
                        Ok(meta) => {
                            let size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
                            open_files.push(Some((file, size)));
                        }
                        Err(err) => {
                            results[chunk_start + slot] = Err(err);
                            open_files.push(None);
                        }
                    },
                    Err(err) => {
                        results[chunk_start + slot] = Err(err);
                        open_files.push(None);
                    }
                }
            }

            let Some(ring) = self.ring.as_mut() else {
                for (slot, path) in chunk.iter().enumerate() {
                    if open_files[slot].is_some() {
                        results[chunk_start + slot] =
                            read_header_sync(path, &mut self.buffers[slot]);
                    }
                }
                continue;
            };

            let mut submitted = 0usize;
            {
                let mut sq = ring.submission();
                for (slot, entry) in open_files.iter().enumerate() {
                    let Some((file, _size)) = entry else {
                        continue;
                    };
                    let buf = &mut self.buffers[slot];
                    let read_len = u32::try_from(self.head_len).unwrap_or(u32::MAX);
                    let read_e =
                        opcode::Read::new(types::Fd(file.as_raw_fd()), buf.as_mut_ptr(), read_len)
                            .offset(0)
                            .build()
                            .user_data(slot as u64);
                    // SAFETY: `file` remains open in `open_files` and `self.buffers[slot]`
                    // remains allocated and unmoved until all submitted CQEs are reaped below.
                    let pushed = unsafe { sq.push(&read_e) };
                    if pushed.is_ok() {
                        submitted += 1;
                    } else {
                        results[chunk_start + slot] =
                            Err(io::Error::other("io_uring submission queue full"));
                    }
                }
            }

            if submitted > 0 {
                if let Err(err) = ring.submit_and_wait(submitted) {
                    for (slot, entry) in open_files.iter().enumerate() {
                        if entry.is_some() {
                            results[chunk_start + slot] =
                                Err(io::Error::new(err.kind(), err.to_string()));
                        }
                    }
                    continue;
                }
                let mut reaped = 0usize;
                while reaped < submitted {
                    let cq = ring.completion();
                    for cqe in cq {
                        let slot = cqe.user_data() as usize;
                        reaped += 1;
                        if slot >= count {
                            continue;
                        }
                        let res = cqe.result();
                        if res < 0 {
                            results[chunk_start + slot] = Err(io::Error::from_raw_os_error(-res));
                        } else {
                            let n = (res as usize).min(self.head_len);
                            let file_size = open_files[slot].as_ref().map_or(0, |(_, s)| *s);
                            results[chunk_start + slot] = Ok(HeaderRead {
                                file_size,
                                head: self.buffers[slot][..n].to_vec(),
                            });
                        }
                    }
                    if reaped < submitted && ring.submit_and_wait(submitted - reaped).is_err() {
                        break;
                    }
                }
            }
            drop(open_files);
        }
        results
    }
}

fn read_header_sync(path: &Path, buf: &mut [u8]) -> io::Result<HeaderRead> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    let file_size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
    let n = file.read_at(buf, 0)?;
    Ok(HeaderRead {
        file_size,
        head: buf[..n].to_vec(),
    })
}

/// Batched `statx` (non-following, `AT_SYMLINK_NOFOLLOW`) using Linux `io_uring`
/// when available, falling back to `std::fs::symlink_metadata`.
pub fn statx_batch(paths: &[&Path]) -> Vec<io::Result<StatxMeta>> {
    if paths.is_empty() {
        return Vec::new();
    }
    #[cfg(target_os = "linux")]
    if is_uring_available()
        && let Ok(res) = statx_batch_uring(paths)
    {
        return res;
    }
    paths.iter().map(|p| stat_fallback(p)).collect()
}

fn stat_fallback(path: &Path) -> io::Result<StatxMeta> {
    let meta = std::fs::symlink_metadata(path)?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    Ok(StatxMeta {
        size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
        mtime_ns,
        inode: meta.ino() as i64,
        is_regular: meta.file_type().is_file(),
    })
}

#[cfg(target_os = "linux")]
fn statx_batch_uring(paths: &[&Path]) -> io::Result<Vec<io::Result<StatxMeta>>> {
    use io_uring::{opcode, types};

    let depth = uring_depth();
    let mut ring = io_uring::IoUring::new(depth)?;
    let depth_usize = depth as usize;
    let mut results: Vec<io::Result<StatxMeta>> = (0..paths.len())
        .map(|_| Err(io::Error::other("pending")))
        .collect();

    for chunk_start in (0..paths.len()).step_by(depth_usize) {
        let chunk_end = (chunk_start + depth_usize).min(paths.len());
        let chunk = &paths[chunk_start..chunk_end];
        let count = chunk.len();

        let mut cpaths: Vec<Option<CString>> = Vec::with_capacity(count);
        for (slot, path) in chunk.iter().enumerate() {
            match CString::new(path.as_os_str().as_bytes()) {
                Ok(c) => cpaths.push(Some(c)),
                Err(_) => {
                    results[chunk_start + slot] = Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "path contains interior NUL byte",
                    ));
                    cpaths.push(None);
                }
            }
        }
        // SAFETY: `libc::statx` is a plain C POD struct where all-zero is a valid
        // initial representation before the kernel fills it in via `IORING_OP_STATX`.
        let zeroed_statx: libc::statx = unsafe { std::mem::zeroed() };
        let mut statx_bufs: Vec<libc::statx> = vec![zeroed_statx; count];

        let mut submitted = 0usize;
        {
            let mut sq = ring.submission();
            for slot in 0..count {
                let Some(cpath) = cpaths[slot].as_ref() else {
                    continue;
                };
                let mask =
                    libc::STATX_TYPE | libc::STATX_INO | libc::STATX_SIZE | libc::STATX_MTIME;
                let statx_ptr = (&mut statx_bufs[slot] as *mut libc::statx).cast::<types::statx>();
                let sqe = opcode::Statx::new(types::Fd(libc::AT_FDCWD), cpath.as_ptr(), statx_ptr)
                    .flags(libc::AT_SYMLINK_NOFOLLOW)
                    .mask(mask)
                    .build()
                    .user_data(slot as u64);
                // SAFETY: `cpaths[slot]` and `statx_bufs[slot]` remain allocated and
                // unmoved until all submitted CQEs in this chunk are reaped below.
                let pushed = unsafe { sq.push(&sqe) };
                if pushed.is_ok() {
                    submitted += 1;
                } else {
                    results[chunk_start + slot] = Err(io::Error::other("io_uring sq full"));
                }
            }
        }

        if submitted > 0 {
            ring.submit_and_wait(submitted)?;
            let mut reaped = 0usize;
            while reaped < submitted {
                for cqe in ring.completion() {
                    let slot = cqe.user_data() as usize;
                    reaped += 1;
                    if slot >= count {
                        continue;
                    }
                    let res = cqe.result();
                    if res < 0 {
                        results[chunk_start + slot] = Err(io::Error::from_raw_os_error(-res));
                    } else {
                        let st = &statx_bufs[slot];
                        let is_regular = (u32::from(st.stx_mode) & libc::S_IFMT) == libc::S_IFREG;
                        let mtime_ns = st
                            .stx_mtime
                            .tv_sec
                            .saturating_mul(1_000_000_000)
                            .saturating_add(i64::from(st.stx_mtime.tv_nsec));
                        results[chunk_start + slot] = Ok(StatxMeta {
                            size: i64::try_from(st.stx_size).unwrap_or(i64::MAX),
                            mtime_ns,
                            inode: st.stx_ino as i64,
                            is_regular,
                        });
                    }
                }
                if reaped < submitted {
                    ring.submit_and_wait(submitted - reaped)?;
                }
            }
        }
        drop(cpaths);
        drop(statx_bufs);
    }
    Ok(results)
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_header_read_and_statx_match_filesystem() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p1 = dir.path().join("a.mkv");
        let p2 = dir.path().join("b.mp4");
        std::fs::write(&p1, b"\x1a\x45\xdf\xa3hello-mkv").expect("write p1");
        std::fs::write(&p2, b"\x00\x00\x00\x18ftypisomhello-mp4").expect("write p2");

        let mut reader = UringBatchReader::new(16, 4096);
        let reads = reader.read_headers_batch(&[p1.as_path(), p2.as_path()]);
        assert_eq!(reads.len(), 2);
        let r1 = reads[0].as_ref().expect("r1");
        let r2 = reads[1].as_ref().expect("r2");
        assert_eq!(r1.head, b"\x1a\x45\xdf\xa3hello-mkv");
        assert_eq!(r1.file_size, 13);
        assert_eq!(r2.head, b"\x00\x00\x00\x18ftypisomhello-mp4");
        assert_eq!(r2.file_size, 21);

        let stats = statx_batch(&[p1.as_path(), p2.as_path()]);
        assert_eq!(stats.len(), 2);
        let s1 = stats[0].as_ref().expect("s1");
        let s2 = stats[1].as_ref().expect("s2");
        assert!(s1.is_regular && s2.is_regular);
        assert_eq!(s1.size, 13);
        assert_eq!(s2.size, 21);
        assert!(s1.inode > 0 && s2.inode > 0);
    }
}
