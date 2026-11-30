use super::Sandbox;
use crate::error::{Result, StrataBoxError};
use crate::models::{
    StreamChannel, StreamFrame, StreamInputResponse, StreamKillResponse, StreamPollRequest,
};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Incremental async frame reader returned by [`Sandbox::stream_shell`].
#[derive(Debug)]
pub struct ShellStream {
    pub(super) sandbox: Sandbox,
    pub(super) stream_id: String,
    pub(super) session_id: String,
    pub(super) wait_ms: u64,
    pub(super) poll_interval: Duration,
    pub(super) deadline: Option<Instant>,
    pub(super) kill_on_cancel: bool,
    pub(super) last_seq: Option<u64>,
    pub(super) done: bool,
    pub(super) buffered: VecDeque<StreamFrame>,
}

impl ShellStream {
    /// Server-assigned interactive stream identifier.
    #[inline]
    pub fn stream_id(&self) -> &str {
        &self.stream_id
    }

    /// Session identifier executing this stream.
    #[inline]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Send interactive stdin bytes (and/or EOF) to the running stream.
    pub async fn write_input(
        &self,
        data: impl AsRef<[u8]>,
        eof: bool,
    ) -> Result<StreamInputResponse> {
        self.sandbox.stream_input(&self.stream_id, data, eof).await
    }

    /// Kill this interactive stream and its process group (`POST /stream/kill`).
    pub async fn kill(&mut self, signal: i32) -> Result<StreamKillResponse> {
        let res = self.sandbox.stream_kill(&self.stream_id, signal).await?;
        self.done = true;
        Ok(res)
    }

    /// Poll and yield the next [`StreamFrame`], returning `Ok(None)` once the stream completes.
    pub async fn next_frame(&mut self) -> Result<Option<StreamFrame>> {
        if let Some(frame) = self.buffered.pop_front() {
            return Ok(Some(frame));
        }
        if self.done {
            return Ok(None);
        }

        loop {
            if let Some(deadline) = self.deadline {
                if Instant::now() >= deadline {
                    if self.kill_on_cancel {
                        let _ = self.sandbox.stream_kill(&self.stream_id, 9).await;
                        self.done = true;
                    }
                    return Err(StrataBoxError::timeout(
                        format!("stream '{}' exceeded timeout", self.stream_id),
                        Some(self.sandbox.edge_id().to_string()),
                    ));
                }
            }

            let mut poll_req = StreamPollRequest::new(&self.stream_id).with_wait_ms(self.wait_ms);
            if let Some(seq) = self.last_seq {
                poll_req = poll_req.with_after_seq(seq);
            }

            let batch = self.sandbox.stream_poll(&poll_req).await?;
            let mut saw_exit = false;
            for frame in batch.frames {
                if self.last_seq.is_some_and(|prev| frame.seq <= prev) {
                    continue;
                }
                self.last_seq = Some(frame.seq);
                if frame.channel == StreamChannel::Exit {
                    saw_exit = true;
                }
                self.buffered.push_back(frame);
            }

            if batch.done || saw_exit {
                self.done = true;
            }

            if let Some(frame) = self.buffered.pop_front() {
                return Ok(Some(frame));
            }
            if self.done {
                return Ok(None);
            }
            if !self.poll_interval.is_zero() {
                tokio::time::sleep(self.poll_interval).await;
            }
        }
    }

    /// Drain all remaining frames until completion.
    pub async fn collect_all(mut self) -> Result<Vec<StreamFrame>> {
        let mut out = Vec::new();
        while let Some(frame) = self.next_frame().await? {
            out.push(frame);
        }
        Ok(out)
    }
}

impl Drop for ShellStream {
    fn drop(&mut self) {
        if self.kill_on_cancel && !self.done {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let sandbox = self.sandbox.clone();
                let stream_id = self.stream_id.clone();
                handle.spawn(async move {
                    let _ = sandbox.stream_kill(stream_id, 9).await;
                });
            }
        }
    }
}
