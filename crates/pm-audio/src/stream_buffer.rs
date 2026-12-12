//! Progressive, seekable streaming buffer for HTTP audio streams.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use futures_util::StreamExt;

struct BufferInner {
    data: Vec<u8>,
    expected_len: Option<u64>,
    finished: bool,
    error: Option<String>,
}

/// Thread-safe shared stream buffer backed by a background Tokio download task.
pub struct StreamHandle {
    inner: Mutex<BufferInner>,
    notify: Condvar,
    cancelled: AtomicBool,
}

impl StreamHandle {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_all();
    }
}

/// Blocking `Read + Seek` view into a progressively downloading HTTP audio stream.
pub struct ProgressiveAudioReader {
    shared: Arc<StreamHandle>,
    pos: u64,
}

impl ProgressiveAudioReader {
    /// Creates an already-completed reader from in-memory bytes (primarily for tests).
    pub fn from_bytes(bytes: Vec<u8>) -> (Self, Arc<StreamHandle>) {
        let len = bytes.len() as u64;
        let shared = Arc::new(StreamHandle {
            inner: Mutex::new(BufferInner {
                data: bytes,
                expected_len: Some(len),
                finished: true,
                error: None,
            }),
            notify: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        (Self { shared: shared.clone(), pos: 0 }, shared)
    }

    /// Starts streaming `url` asynchronously into a seekable progressive buffer.
    pub fn spawn_http(
        runtime: &tokio::runtime::Handle,
        client: reqwest::Client,
        url: String,
        content_length: Option<u64>,
    ) -> (Self, Arc<StreamHandle>) {
        let initial_cap = content_length.unwrap_or(0).min(16 * 1024 * 1024) as usize;
        let shared = Arc::new(StreamHandle {
            inner: Mutex::new(BufferInner {
                data: Vec::with_capacity(initial_cap),
                expected_len: content_length,
                finished: false,
                error: None,
            }),
            notify: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });

        let writer = shared.clone();
        runtime.spawn(async move {
            let result = async {
                let response = client
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| format!("stream request failed: {e}"))?;
                if !response.status().is_success() {
                    return Err(format!("stream HTTP status {}", response.status()));
                }

                if let Some(len) = response.content_length() {
                    let mut guard = writer.inner.lock().unwrap();
                    if guard.expected_len.is_none() {
                        guard.expected_len = Some(len);
                    }
                }

                let mut stream = response.bytes_stream();
                while let Some(chunk) = stream.next().await {
                    if writer.cancelled.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    let bytes = chunk.map_err(|e| format!("stream chunk error: {e}"))?;
                    let mut guard = writer.inner.lock().unwrap();
                    guard.data.extend_from_slice(&bytes);
                    writer.notify.notify_all();
                }
                Ok(())
            }
            .await;

            let mut guard = writer.inner.lock().unwrap();
            match result {
                Ok(()) => {
                    guard.expected_len = Some(guard.data.len() as u64);
                    guard.finished = true;
                }
                Err(msg) => {
                    guard.error = Some(msg);
                    guard.finished = true;
                }
            }
            writer.notify.notify_all();
        });

        (Self { shared: shared.clone(), pos: 0 }, shared)
    }

    fn wait_for_total_len(&self) -> io::Result<u64> {
        let mut guard = self.shared.inner.lock().unwrap();
        loop {
            if self.shared.cancelled.load(Ordering::SeqCst) {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stream cancelled"));
            }
            if let Some(ref err) = guard.error {
                return Err(io::Error::other(err.clone()));
            }
            if let Some(len) = guard.expected_len {
                return Ok(len);
            }
            if guard.finished {
                return Ok(guard.data.len() as u64);
            }
            guard = self.shared.notify.wait(guard).unwrap();
        }
    }
}

impl Read for ProgressiveAudioReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut guard = self.shared.inner.lock().unwrap();
        loop {
            if self.shared.cancelled.load(Ordering::SeqCst) {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stream cancelled"));
            }
            if let Some(ref err) = guard.error {
                return Err(io::Error::other(err.clone()));
            }

            let pos = self.pos as usize;
            if pos < guard.data.len() {
                let available = &guard.data[pos..];
                let to_copy = available.len().min(buf.len());
                buf[..to_copy].copy_from_slice(&available[..to_copy]);
                self.pos += to_copy as u64;
                return Ok(to_copy);
            }

            if guard.finished {
                return Ok(0);
            }

            guard = self.shared.notify.wait(guard).unwrap();
        }
    }
}

impl Seek for ProgressiveAudioReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let next = match pos {
            SeekFrom::Start(offset) => offset as i64,
            SeekFrom::Current(delta) => self.pos as i64 + delta,
            SeekFrom::End(delta) => {
                let total = self.wait_for_total_len()? as i64;
                total + delta
            }
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot seek before start of stream",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progressive_reader_reads_and_seeks_across_boundaries() {
        let (mut reader, _handle) = ProgressiveAudioReader::from_bytes(b"hello world".to_vec());
        let mut head = [0_u8; 5];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"hello");

        assert_eq!(reader.seek(SeekFrom::End(-5)).unwrap(), 6);
        let mut tail = [0_u8; 5];
        reader.read_exact(&mut tail).unwrap();
        assert_eq!(&tail, b"world");

        assert_eq!(reader.seek(SeekFrom::Start(0)).unwrap(), 0);
        assert!(reader.seek(SeekFrom::Current(-1)).is_err());
    }

    #[test]
    fn cancelled_reader_unblocks_with_broken_pipe() {
        let shared = Arc::new(StreamHandle {
            inner: Mutex::new(BufferInner {
                data: Vec::new(),
                expected_len: None,
                finished: false,
                error: None,
            }),
            notify: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        let mut reader = ProgressiveAudioReader {
            shared: shared.clone(),
            pos: 0,
        };
        let waiter = std::thread::spawn(move || {
            let mut buf = [0_u8; 8];
            reader.read(&mut buf)
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        shared.cancel();
        let err = waiter.join().unwrap().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }
}
