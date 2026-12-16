//! Progressive, seekable streaming buffer for HTTP audio streams.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use futures_util::StreamExt;
use tracing::error;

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

    pub fn error(&self) -> Option<String> {
        self.inner.lock().unwrap().error.clone()
    }

    /// Blocks until at least 1 payload byte arrives, the stream is cancelled, or an HTTP/IO error occurs.
    ///
    /// Catching HTTP errors and 0-byte bodies before invoking `rodio::Decoder` prevents Symphonia's
    /// probe loop from masking real network/403 errors as `"The format of the data has not been recognized."`.
    pub fn wait_for_initial_data(&self) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap();
        loop {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err("stream cancelled".to_owned());
            }
            if let Some(ref err) = guard.error {
                return Err(err.clone());
            }
            if !guard.data.is_empty() {
                return Ok(());
            }
            if guard.finished {
                return Err("HTTP audio stream returned 0 bytes".to_owned());
            }
            guard = self.notify.wait(guard).unwrap();
        }
    }
}

fn build_stream_request(
    client: &reqwest::Client,
    url: &str,
    user_agent: Option<&str>,
) -> reqwest::RequestBuilder {
    let mut req = client
        .get(url)
        .header("Origin", "https://www.youtube.com")
        .header("Referer", "https://www.youtube.com/")
        .header(reqwest::header::ACCEPT, "*/*");
    if let Some(ua) = user_agent {
        req = req.header(reqwest::header::USER_AGENT, ua);
    }
    req
}

fn append_range_params(url: &str, start: u64, end: u64, rn: u32) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}range={start}-{end}&rn={rn}")
}

fn parse_total_from_content_range(resp: &reqwest::Response) -> Option<u64> {
    resp.headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|h| h.to_str().ok())
        .and_then(|cr| cr.rsplit('/').next())
        .and_then(|total| total.trim().parse::<u64>().ok())
}

async fn pump_response_chunks(
    resp: reqwest::Response,
    writer: &Arc<StreamHandle>,
) -> Result<u64, String> {
    let mut written: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if writer.cancelled.load(Ordering::SeqCst) {
            return Ok(written);
        }
        let bytes = chunk.map_err(|e| format!("stream chunk error: {e}"))?;
        if bytes.is_empty() {
            continue;
        }
        written += bytes.len() as u64;
        let mut guard = writer.inner.lock().unwrap();
        guard.data.extend_from_slice(&bytes);
        writer.notify.notify_all();
    }
    Ok(written)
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

    /// Starts streaming `url` asynchronously into a progressive buffer, seeding immediately with any
    /// already-probed `initial_bytes` prefix `[0..N)` and continuing any open `initial_response`
    /// stream without making a duplicate HTTP request for Chunk 0.
    pub fn spawn_http(
        runtime: &tokio::runtime::Handle,
        client: reqwest::Client,
        url: String,
        user_agent: Option<String>,
        content_length: Option<u64>,
        initial_bytes: Vec<u8>,
        initial_response: Option<reqwest::Response>,
    ) -> (Self, Arc<StreamHandle>) {
        let seeded_len = initial_bytes.len() as u64;
        let already_complete = content_length.is_some_and(|len| len > 0 && seeded_len >= len);
        let initial_cap = content_length
            .unwrap_or(seeded_len)
            .max(seeded_len)
            .min(16 * 1024 * 1024) as usize;
        let mut data = Vec::with_capacity(initial_cap);
        data.extend_from_slice(&initial_bytes);

        let shared = Arc::new(StreamHandle {
            inner: Mutex::new(BufferInner {
                data,
                expected_len: content_length,
                finished: already_complete,
                error: None,
            }),
            notify: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });

        if already_complete {
            return (Self { shared: shared.clone(), pos: 0 }, shared);
        }

        let writer = shared.clone();
        runtime.spawn(async move {
            // 1 MB chunks balance fast HTTP/2 chunk delivery against minimal round-trips.
            const CHUNK_SIZE: u64 = 1024 * 1024;
            let result: Result<(), String> = async {
                let is_googlevideo = url.contains("googlevideo.com");
                if !is_googlevideo {
                    if let Some(live_resp) = initial_response {
                        match pump_response_chunks(live_resp, &writer).await {
                            Ok(_) => return Ok(()),
                            Err(err) if writer.cancelled.load(Ordering::SeqCst) => return Err(err),
                            Err(_) => {}
                        }
                    }
                    let resume_from = { writer.inner.lock().unwrap().data.len() as u64 };
                    let mut req = build_stream_request(&client, &url, user_agent.as_deref());
                    if resume_from > 0 {
                        req = req.header(reqwest::header::RANGE, format!("bytes={resume_from}-"));
                    }
                    let resp = req
                        .send()
                        .await
                        .map_err(|e| format!("stream request failed: {e}"))?;
                    let status = resp.status();
                    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && resume_from > 0 {
                        return Ok(());
                    }
                    if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
                        return Err(format!("stream HTTP status {status}"));
                    }
                    // If a non-YouTube host ignored `Range` and sent the full 200 body from 0,
                    // replace the seeded prefix instead of duplicating `[0..resume_from)`.
                    if status == reqwest::StatusCode::OK && resume_from > 0 {
                        writer.inner.lock().unwrap().data.clear();
                    }
                    if let Some(len) = parse_total_from_content_range(&resp)
                        .or_else(|| (status == reqwest::StatusCode::OK).then(|| resp.content_length()).flatten())
                    {
                        let mut guard = writer.inner.lock().unwrap();
                        if guard.expected_len.is_none() {
                            guard.expected_len = Some(len);
                        }
                    }
                    pump_response_chunks(resp, &writer).await?;
                    return Ok(());
                }

                let mut total = content_length.unwrap_or(0);
                let mut downloaded = seeded_len;
                let had_live_resp = initial_response.is_some();
                let mut chunk_index: u32 = if had_live_resp {
                    1
                } else if seeded_len > 16_384 {
                    2
                } else {
                    u32::from(seeded_len > 0)
                };
                let mut chunk_retries: u8 = 0;

                if let Some(live_resp) = initial_response {
                    match pump_response_chunks(live_resp, &writer).await {
                        Ok(live_bytes) => {
                            downloaded += live_bytes;
                            if live_bytes == 0
                                || (total > 0 && downloaded >= total)
                                || (total == 0 && downloaded < CHUNK_SIZE)
                            {
                                return Ok(());
                            }
                        }
                        Err(_) if !writer.cancelled.load(Ordering::SeqCst) => {
                            chunk_retries = 1;
                            downloaded = {
                                let guard = writer.inner.lock().unwrap();
                                guard.data.len() as u64
                            };
                        }
                        Err(err) => return Err(err),
                    }
                }

                loop {
                    if writer.cancelled.load(Ordering::SeqCst)
                        || (total > 0 && downloaded >= total)
                    {
                        break;
                    }
                    let end = if total > 0 {
                        (downloaded + CHUNK_SIZE - 1).min(total - 1)
                    } else {
                        downloaded + CHUNK_SIZE - 1
                    };
                    let chunk_url = append_range_params(&url, downloaded, end, chunk_index);
                    let resp_res = build_stream_request(&client, &chunk_url, user_agent.as_deref())
                        .send()
                        .await;
                    let mut resp = match resp_res {
                        Ok(r) => r,
                        Err(_e) if chunk_retries < 2 => {
                            chunk_retries += 1;
                            tokio::time::sleep(std::time::Duration::from_millis(
                                150 * u64::from(chunk_retries),
                            ))
                            .await;
                            continue;
                        }
                        Err(e) => return Err(format!("stream request failed: {e}")),
                    };

                    let mut is_full_fallback = false;
                    if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && downloaded > 0 {
                        break;
                    }
                    if !resp.status().is_success()
                        && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT
                    {
                        if chunk_index == 0 {
                            let plain = build_stream_request(&client, &url, user_agent.as_deref())
                                .send()
                                .await
                                .map_err(|e| format!("stream request failed: {e}"))?;
                            if !plain.status().is_success() {
                                return Err(format!("stream HTTP status {}", plain.status()));
                            }
                            resp = plain;
                            is_full_fallback = true;
                        } else {
                            return Err(format!(
                                "stream HTTP status {} at byte {downloaded}",
                                resp.status()
                            ));
                        }
                    }

                    if total == 0 {
                        let discovered_total = parse_total_from_content_range(&resp)
                            .or_else(|| is_full_fallback.then(|| resp.content_length()).flatten());
                        if let Some(len) = discovered_total {
                            total = len;
                            writer.inner.lock().unwrap().expected_len = Some(len);
                        }
                    }

                    match pump_response_chunks(resp, &writer).await {
                        Ok(chunk_bytes) => {
                            chunk_retries = 0;
                            downloaded += chunk_bytes;
                            chunk_index = chunk_index.wrapping_add(1);

                            if is_full_fallback
                                || chunk_bytes == 0
                                || (total > 0 && downloaded >= total)
                                || (total == 0 && chunk_bytes < CHUNK_SIZE)
                            {
                                break;
                            }
                        }
                        Err(_err)
                            if chunk_retries < 2 && !writer.cancelled.load(Ordering::SeqCst) =>
                        {
                            // Resume cleanly from the exact byte already committed to `guard.data`.
                            chunk_retries += 1;
                            downloaded = {
                                let guard = writer.inner.lock().unwrap();
                                guard.data.len() as u64
                            };
                            tokio::time::sleep(std::time::Duration::from_millis(
                                150 * u64::from(chunk_retries),
                            ))
                            .await;
                        }
                        Err(err) => return Err(err),
                    }
                }
                Ok(())
            }
            .await;

            if let Err(ref msg) = result
                && !writer.cancelled.load(Ordering::SeqCst)
            {
                error!(error = %msg, "HTTP audio stream background download failed");
            }
            let mut guard = writer.inner.lock().unwrap();
            match result {
                Ok(()) => {
                    if guard.data.is_empty() && !writer.cancelled.load(Ordering::SeqCst) {
                        guard.error = Some("HTTP audio stream returned 0 bytes".to_owned());
                    } else {
                        guard.expected_len = Some(guard.data.len() as u64);
                    }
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

            // Serve all valid buffered bytes before surfacing a subsequent chunk download error.
            let pos = self.pos as usize;
            if pos < guard.data.len() {
                let available = &guard.data[pos..];
                let to_copy = available.len().min(buf.len());
                buf[..to_copy].copy_from_slice(&available[..to_copy]);
                self.pos += to_copy as u64;
                return Ok(to_copy);
            }

            if let Some(ref err) = guard.error {
                return Err(io::Error::other(err.clone()));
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

    #[test]
    fn wait_for_initial_data_surfaces_http_and_empty_body_errors() {
        let (_r, ok_handle) = ProgressiveAudioReader::from_bytes(b"ftyp".to_vec());
        assert!(ok_handle.wait_for_initial_data().is_ok());

        let empty_handle = Arc::new(StreamHandle {
            inner: Mutex::new(BufferInner {
                data: Vec::new(),
                expected_len: Some(0),
                finished: true,
                error: None,
            }),
            notify: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        assert_eq!(
            empty_handle.wait_for_initial_data().unwrap_err(),
            "HTTP audio stream returned 0 bytes"
        );

        let err_handle = Arc::new(StreamHandle {
            inner: Mutex::new(BufferInner {
                data: Vec::new(),
                expected_len: None,
                finished: true,
                error: Some("stream HTTP status 403 Forbidden".to_owned()),
            }),
            notify: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        assert_eq!(
            err_handle.wait_for_initial_data().unwrap_err(),
            "stream HTTP status 403 Forbidden"
        );
    }

    #[test]
    fn spawn_http_completes_immediately_when_initial_bytes_cover_content_length() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let seed = b"ftypM4A test".to_vec();
        let (mut reader, handle) = ProgressiveAudioReader::spawn_http(
            rt.handle(),
            reqwest::Client::new(),
            "http://127.0.0.1:0/unused".to_owned(),
            None,
            Some(seed.len() as u64),
            seed.clone(),
            None,
        );
        assert!(handle.wait_for_initial_data().is_ok());
        let mut out = Vec::new();
        reader.read_to_end(&mut out).unwrap();
        assert_eq!(out, seed);
    }

    #[test]
    fn reader_drains_buffered_bytes_before_surfacing_background_error() {
        let shared = Arc::new(StreamHandle {
            inner: Mutex::new(BufferInner {
                data: b"buffered-prefix".to_vec(),
                expected_len: Some(64),
                finished: true,
                error: Some("stream HTTP status 403 Forbidden".to_owned()),
            }),
            notify: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        assert_eq!(
            shared.error().as_deref(),
            Some("stream HTTP status 403 Forbidden")
        );

        let mut reader = ProgressiveAudioReader {
            shared,
            pos: 0,
        };
        let mut head = [0_u8; 15];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"buffered-prefix");

        let mut tail = [0_u8; 4];
        let err = reader.read(&mut tail).unwrap_err();
        assert!(err.to_string().contains("403 Forbidden"));
    }

    #[test]
    fn spawn_http_resumes_live_response_without_duplicating_prefix() {
        use std::io::Write;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let full_payload: Vec<u8> = (0..32_768).map(|i| (i % 251) as u8).collect();
        let expected = full_payload.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0_u8; 1024];
            let _ = stream.read(&mut req_buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                full_payload.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&full_payload[..8_192]).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(15));
            stream.write_all(&full_payload[8_192..]).unwrap();
            stream.flush().unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://{addr}/audio.m4a");
        let (prefix, live_resp) = rt.block_on(async {
            let mut resp = client.get(&url).send().await.unwrap();
            assert_eq!(resp.status(), reqwest::StatusCode::OK);
            let mut head = Vec::new();
            while head.len() < 4_096 {
                let chunk = resp.chunk().await.unwrap().unwrap();
                head.extend_from_slice(&chunk);
            }
            (head, resp)
        });

        let (mut reader, handle) = ProgressiveAudioReader::spawn_http(
            rt.handle(),
            client,
            url,
            None,
            Some(expected.len() as u64),
            prefix,
            Some(live_resp),
        );
        assert!(handle.wait_for_initial_data().is_ok());

        let mut received = Vec::new();
        // Drive reads while Tokio pumps the remainder of `live_resp` on the same thread via runtime.
        let reader_thread = std::thread::spawn(move || {
            reader.read_to_end(&mut received).unwrap();
            received
        });
        rt.block_on(async {
            while !handle.inner.lock().unwrap().finished {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        });
        let received = reader_thread.join().unwrap();
        server.join().unwrap();
        assert_eq!(received.len(), expected.len());
        assert_eq!(received, expected);
    }
}
