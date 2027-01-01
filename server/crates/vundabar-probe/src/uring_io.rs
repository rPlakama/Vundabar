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

/// Borrowed header bytes + file size yielded by [`UringBatchReader::with_headers_batch`]
/// directly from the reusable ring buffers (zero extra copy).
#[derive(Debug, Clone, Copy)]
pub struct HeaderSlice<'a> {
    pub file_size: i64,
    pub head: &'a [u8],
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
    ///
    /// Prefer [`Self::with_headers_batch`] on hot batch paths to parse directly
    /// from the reusable ring buffers without allocating a second copy.
    pub fn read_headers_batch(&mut self, paths: &[&Path]) -> Vec<io::Result<HeaderRead>> {
        let mut out = Vec::with_capacity(paths.len());
        self.with_headers_batch(paths, |_offset, chunk| {
            for res in chunk {
                out.push(match res {
                    Ok(hdr) => Ok(HeaderRead {
                        file_size: hdr.file_size,
                        head: hdr.head.to_vec(),
                    }),
                    Err(err) => Err(io::Error::new(err.kind(), err.to_string())),
                });
            }
        });
        out
    }

    /// Read up to `head_len` bytes from each path in `paths` in chunks of at
    /// most `self.depth`, passing borrowed slices pointing straight into the
    /// reusable ring buffers to `on_chunk(chunk_start, slices)` with zero
    /// `.to_vec()` duplication.
    pub fn with_headers_batch<F>(&mut self, paths: &[&Path], mut on_chunk: F)
    where
        F: FnMut(usize, &[io::Result<HeaderSlice<'_>>]),
    {
        self.with_headers_and_files_batch(paths, |offset, slices, _files| {
            on_chunk(offset, slices);
        });
    }

    pub(crate) fn with_headers_and_files_batch<F>(&mut self, paths: &[&Path], mut on_chunk: F)
    where
        F: FnMut(usize, &[io::Result<HeaderSlice<'_>>], &[Option<File>]),
    {
        if paths.is_empty() {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.ring.is_some() {
            self.with_headers_uring(paths, &mut on_chunk);
            return;
        }
        self.with_headers_pread(paths, &mut on_chunk);
    }

    fn with_headers_pread<F>(&mut self, paths: &[&Path], on_chunk: &mut F)
    where
        F: FnMut(usize, &[io::Result<HeaderSlice<'_>>], &[Option<File>]),
    {
        for chunk_start in (0..paths.len()).step_by(self.depth) {
            let chunk_end = (chunk_start + self.depth).min(paths.len());
            let chunk = &paths[chunk_start..chunk_end];
            let mut outcomes = Vec::with_capacity(chunk.len());
            let mut files = Vec::with_capacity(chunk.len());
            for (path, buf) in chunk.iter().zip(self.buffers.iter_mut()) {
                match read_header_into(path, buf) {
                    Ok((file, file_size, n)) => {
                        outcomes.push(Ok((file_size, n)));
                        files.push(Some(file));
                    }
                    Err(err) => {
                        outcomes.push(Err(err));
                        files.push(None);
                    }
                }
            }
            let slices = build_header_slices(&self.buffers, outcomes);
            on_chunk(chunk_start, &slices, &files);
        }
    }

    #[cfg(target_os = "linux")]
    fn with_headers_uring<F>(&mut self, paths: &[&Path], on_chunk: &mut F)
    where
        F: FnMut(usize, &[io::Result<HeaderSlice<'_>>], &[Option<File>]),
    {
        use io_uring::{opcode, types};

        for chunk_start in (0..paths.len()).step_by(self.depth) {
            let chunk_end = (chunk_start + self.depth).min(paths.len());
            let chunk = &paths[chunk_start..chunk_end];
            let count = chunk.len();

            let mut outcomes: Vec<io::Result<(i64, usize)>> = (0..count)
                .map(|_| Err(io::Error::other("pending")))
                .collect();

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
                            outcomes[slot] = Err(err);
                            open_files.push(None);
                        }
                    },
                    Err(err) => {
                        outcomes[slot] = Err(err);
                        open_files.push(None);
                    }
                }
            }

            let Some(ring) = self.ring.as_mut() else {
                let mut files: Vec<Option<File>> = Vec::with_capacity(count);
                for slot in 0..count {
                    if let Some((file, size)) = open_files[slot].take() {
                        match read_header_from_open_file(&file, size, &mut self.buffers[slot]) {
                            Ok(n) => {
                                outcomes[slot] = Ok((size, n));
                                files.push(Some(file));
                            }
                            Err(err) => {
                                outcomes[slot] = Err(err);
                                files.push(None);
                            }
                        }
                    } else {
                        files.push(None);
                    }
                }
                let slices = build_header_slices(&self.buffers, outcomes);
                on_chunk(chunk_start, &slices, &files);
                continue;
            };

            let mut submitted = 0usize;
            {
                let mut sq = ring.submission();
                for (slot, entry) in open_files.iter().enumerate() {
                    let Some((file, size)) = entry else {
                        continue;
                    };
                    let buf = &mut self.buffers[slot];
                    let target_len = if *size > 0 {
                        usize::try_from(*size)
                            .unwrap_or(self.head_len)
                            .min(self.head_len)
                    } else {
                        0
                    };
                    if target_len == 0 {
                        outcomes[slot] = Ok((*size, 0));
                        continue;
                    }
                    let read_len = u32::try_from(target_len).unwrap_or(u32::MAX);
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
                        outcomes[slot] = Err(io::Error::other("io_uring submission queue full"));
                    }
                }
            }

            if submitted > 0 {
                if let Err(err) = ring.submit_and_wait(submitted) {
                    for (slot, entry) in open_files.iter().enumerate() {
                        if entry.is_some() {
                            outcomes[slot] = Err(io::Error::new(err.kind(), err.to_string()));
                        }
                    }
                } else {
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
                                outcomes[slot] = Err(io::Error::from_raw_os_error(-res));
                            } else {
                                let n = (res as usize).min(self.head_len);
                                let file_size = open_files[slot].as_ref().map_or(0, |(_, s)| *s);
                                outcomes[slot] = Ok((file_size, n));
                            }
                        }
                        if reaped < submitted && ring.submit_and_wait(submitted - reaped).is_err() {
                            break;
                        }
                    }
                }
            }
            let files: Vec<Option<File>> = open_files
                .into_iter()
                .enumerate()
                .map(|(slot, entry)| {
                    if outcomes[slot].is_ok() {
                        entry.map(|(file, _)| file)
                    } else {
                        None
                    }
                })
                .collect();
            let slices = build_header_slices(&self.buffers, outcomes);
            on_chunk(chunk_start, &slices, &files);
        }
    }
}

fn build_header_slices<'a>(
    buffers: &'a [Vec<u8>],
    outcomes: Vec<io::Result<(i64, usize)>>,
) -> Vec<io::Result<HeaderSlice<'a>>> {
    outcomes
        .into_iter()
        .zip(buffers.iter())
        .map(|(res, buf)| {
            res.map(|(file_size, n)| HeaderSlice {
                file_size,
                head: &buf[..n.min(buf.len())],
            })
        })
        .collect()
}

fn read_header_from_open_file(file: &File, file_size: i64, buf: &mut [u8]) -> io::Result<usize> {
    let target_len = if file_size > 0 {
        usize::try_from(file_size)
            .unwrap_or(buf.len())
            .min(buf.len())
    } else {
        0
    };
    if target_len > 0 {
        file.read_at(&mut buf[..target_len], 0)
    } else {
        Ok(0)
    }
}

fn read_header_into(path: &Path, buf: &mut [u8]) -> io::Result<(File, i64, usize)> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    let file_size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
    let n = read_header_from_open_file(&file, file_size, buf)?;
    Ok((file, file_size, n))
}

/// Read up to `max_len` header bytes from a single file without creating an
/// `io_uring` ring or allocating a batch buffer pool.
pub(crate) fn read_single_header(path: &Path, max_len: usize) -> io::Result<(File, HeaderRead)> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    let file_size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
    let target = usize::try_from(meta.len()).unwrap_or(max_len).min(max_len);
    let mut head = vec![0u8; target];
    let n = if target > 0 {
        file.read_at(&mut head, 0)?
    } else {
        0
    };
    head.truncate(n);
    Ok((file, HeaderRead { file_size, head }))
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
