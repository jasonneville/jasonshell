//! Raw-byte terminal output stream (audit IPC-17).
//!
//! The PTY reader thread appends bytes to a bounded ring; a per-session flusher thread
//! coalesces them into frames and writes them to the attached sink (a Tauri `Channel`).
//! No UTF-8 decoding and no JSON happen here: xterm.js decodes the bytes.
//!
//! # Stream positions
//!
//! Every output byte has an absolute position (`total` counts bytes produced since the
//! session started). The ring keeps the newest [`REPLAY_RING_BYTES`] bytes
//! `[total - ring.len(), total)`. `sent` is the position up to which the current sink was
//! given data and `acked` the position the renderer confirmed. The ring doubles as the
//! pending buffer: if the sink is slow and the ring wraps past `sent`, the skipped range is
//! reported with a GAP frame and the next OUTPUT frame continues after it. Memory per
//! session is therefore bounded by the ring plus the unacknowledged window, and the PTY
//! reader is never blocked.
//!
//! # Frame format (one Channel message each, raw bytes)
//!
//! ```text
//! byte 0   tag
//! 0x01 OUTPUT  [tag][offset u64 LE][bytes...]   bytes occupy stream positions offset..offset+len
//! 0x02 GAP     [tag][offset u64 LE][lost u64 LE] positions offset..offset+lost were dropped;
//!                                                the next OUTPUT starts at offset+lost
//! 0x03 CWD     [tag][utf-8 working directory]
//! 0x04 CLOSED  [tag][utf-8 reason, may be empty] sent once, after the final OUTPUT
//! ```
//!
//! Frames reach one sink strictly in order (a single flusher thread writes under the state
//! lock, and Tauri's channel index preserves order to JS). Attach is atomic: the replay and
//! the switch to live delivery happen under the same lock, and the renderer passes the
//! position it has already received, so nothing is duplicated or skipped across a re-attach.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const TAG_OUTPUT: u8 = 0x01;
pub(crate) const TAG_GAP: u8 = 0x02;
pub(crate) const TAG_CWD: u8 = 0x03;
pub(crate) const TAG_CLOSED: u8 = 0x04;

/// Same budget as the renderer's `TERMINAL_REPLAY_LIMIT` (256 Ki), counted in bytes.
pub(crate) const REPLAY_RING_BYTES: usize = 262_144;
/// Largest OUTPUT payload per frame; a full frame flushes immediately.
pub(crate) const FRAME_MAX_PAYLOAD: usize = 64 * 1024;
/// Output arriving within this window of the previous flush is coalesced. A byte that arrives
/// after the stream was idle for longer flushes immediately (typing echo).
pub(crate) const COALESCE_WINDOW: Duration = Duration::from_millis(12);
/// Unacknowledged bytes allowed in flight to the renderer before the flusher waits for an ack.
pub(crate) const SEND_WINDOW_BYTES: u64 = 1024 * 1024;

pub(crate) trait FrameSink: Send + Sync {
    fn send(&self, frame: Vec<u8>) -> Result<(), String>;
}

struct State {
    ring: VecDeque<u8>,
    ring_cap: usize,
    total: u64,
    sent: u64,
    acked: u64,
    sink: Option<Arc<dyn FrameSink>>,
    /// Token of the attach that installed `sink`; detach and ack only act for the matching owner, so a
    /// stale pane (disposed after a newer one attached) cannot remove or advance the newer sink.
    sink_owner: u64,
    cwd: String,
    cwd_dirty: bool,
    closed: bool,
    closed_reason: String,
    closed_sent: bool,
    shutdown: bool,
    stopping: bool,
    reader_done: bool,
    last_flush: Instant,
    last_output: Instant,
}

#[derive(Default)]
pub(crate) struct StreamStats {
    pub(crate) frames: AtomicU64,
    pub(crate) bytes: AtomicU64,
    pub(crate) gaps: AtomicU64,
}

pub(crate) struct TerminalStream {
    state: Mutex<State>,
    wake: Condvar,
    pub(crate) stats: StreamStats,
    last_output_ms: AtomicU64,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub(crate) fn output_frame(offset: u64, bytes: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(9 + bytes.len());
    frame.push(TAG_OUTPUT);
    frame.extend_from_slice(&offset.to_le_bytes());
    frame.extend_from_slice(bytes);
    frame
}

pub(crate) fn gap_frame(offset: u64, lost: u64) -> Vec<u8> {
    let mut frame = Vec::with_capacity(17);
    frame.push(TAG_GAP);
    frame.extend_from_slice(&offset.to_le_bytes());
    frame.extend_from_slice(&lost.to_le_bytes());
    frame
}

fn text_frame(tag: u8, text: &str) -> Vec<u8> {
    let mut frame = Vec::with_capacity(1 + text.len());
    frame.push(tag);
    frame.extend_from_slice(text.as_bytes());
    frame
}

/// Appends the ring bytes `[start, start + len)` (ring-relative indexes) to `out`.
fn copy_ring(ring: &VecDeque<u8>, start: usize, len: usize, out: &mut Vec<u8>) {
    let (front, back) = ring.as_slices();
    if start < front.len() {
        let take = len.min(front.len() - start);
        out.extend_from_slice(&front[start..start + take]);
        if take < len {
            out.extend_from_slice(&back[..len - take]);
        }
    } else {
        let offset = start - front.len();
        out.extend_from_slice(&back[offset..offset + len]);
    }
}

impl State {
    fn ring_start(&self) -> u64 {
        self.total - self.ring.len() as u64
    }

    fn inflight(&self) -> u64 {
        self.sent.saturating_sub(self.acked)
    }

    fn has_work(&self) -> bool {
        if self.sink.is_none() {
            return false;
        }
        // Once the stream is closed or shutting down the window no longer applies: the tail and CLOSED
        // must still be handed to the sink.
        let window_open = self.inflight() < SEND_WINDOW_BYTES || self.closed || self.shutdown;
        let output_ready = self.sent < self.total && window_open;
        let close_ready = self.closed && !self.closed_sent && self.sent == self.total;
        self.cwd_dirty || output_ready || close_ready
    }

    /// Advances `position` (inside the ring) past UTF-8 continuation bytes so a replay never
    /// starts in the middle of a code point. At most three bytes are skipped.
    fn align_to_char_boundary(&self, mut position: u64) -> u64 {
        let ring_start = self.ring_start();
        let mut skipped = 0;
        while position < self.total && skipped < 3 {
            let byte = self.ring[(position - ring_start) as usize];
            if byte & 0b1100_0000 != 0b1000_0000 {
                break;
            }
            position += 1;
            skipped += 1;
        }
        position
    }
}

impl TerminalStream {
    pub(crate) fn new(ring_cap: usize) -> Arc<Self> {
        let now = Instant::now();
        Arc::new(Self {
            state: Mutex::new(State {
                ring: VecDeque::new(),
                ring_cap: ring_cap.max(FRAME_MAX_PAYLOAD),
                total: 0,
                sent: 0,
                acked: 0,
                sink: None,
                sink_owner: 0,
                cwd: String::new(),
                cwd_dirty: false,
                closed: false,
                closed_reason: String::new(),
                closed_sent: false,
                shutdown: false,
                stopping: false,
                reader_done: false,
                last_flush: now.checked_sub(COALESCE_WINDOW * 4).unwrap_or(now),
                last_output: now,
            }),
            wake: Condvar::new(),
            stats: StreamStats::default(),
            last_output_ms: AtomicU64::new(0),
        })
    }

    /// Starts the flusher thread. It ends after [`shutdown`](Self::shutdown) once nothing is left to send.
    pub(crate) fn spawn_flusher(self: &Arc<Self>) -> std::io::Result<thread::JoinHandle<()>> {
        let stream = Arc::clone(self);
        thread::Builder::new()
            .name("jasonshell-terminal-flusher".into())
            .spawn(move || stream.flush_loop())
    }

    /// Reader side: records bytes the PTY produced. Never blocks on the renderer.
    pub(crate) fn push(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut state = lock(&self.state);
        if state.closed {
            // Nothing may follow CLOSED (a straggling reader after the exit was announced).
            return;
        }
        state.ring.extend(bytes.iter().copied());
        state.total += bytes.len() as u64;
        let excess = state.ring.len().saturating_sub(state.ring_cap);
        if excess > 0 {
            state.ring.drain(..excess);
        }
        state.last_output = Instant::now();
        drop(state);
        self.last_output_ms.store(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |elapsed| elapsed.as_millis() as u64),
            Ordering::Relaxed,
        );
        self.wake.notify_all();
    }

    pub(crate) fn total(&self) -> u64 {
        lock(&self.state).total
    }

    /// The reader thread reached EOF or failed; no more bytes will be pushed.
    pub(crate) fn reader_done(&self) {
        lock(&self.state).reader_done = true;
        self.wake.notify_all();
    }

    /// True once the reader finished, or no byte arrived for `quiet`.
    pub(crate) fn is_quiet(&self, quiet: Duration) -> bool {
        let state = lock(&self.state);
        state.reader_done || state.last_output.elapsed() >= quiet
    }

    pub(crate) fn set_cwd(&self, cwd: &str) {
        let mut state = lock(&self.state);
        if state.cwd != cwd {
            state.cwd = cwd.to_string();
            state.cwd_dirty = true;
            drop(state);
            self.wake.notify_all();
        }
    }

    /// Ends the stream: optional trailing system text becomes the last output, then one CLOSED frame
    /// follows it. Idempotent.
    pub(crate) fn finish(&self, trailing_text: Option<&str>, reason: &str) {
        let mut state = lock(&self.state);
        if state.closed {
            return;
        }
        if let Some(text) = trailing_text {
            state.ring.extend(text.as_bytes().iter().copied());
            state.total += text.len() as u64;
            let excess = state.ring.len().saturating_sub(state.ring_cap);
            if excess > 0 {
                state.ring.drain(..excess);
            }
        }
        state.closed = true;
        state.closed_reason = reason.to_string();
        drop(state);
        self.wake.notify_all();
    }

    /// Blocks (bounded) until everything sendable, including the CLOSED frame, reached the sink or
    /// there is nothing the sink can still receive. Lets the closed *event* follow the CLOSED frame.
    pub(crate) fn wait_delivered(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        while state.has_work() {
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            state = self
                .wake
                .wait_timeout(state, (deadline - now).min(Duration::from_millis(10)))
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
    }

    /// The session is being stopped by its owner; the exit watcher leaves the ending to the drain.
    pub(crate) fn mark_stopping(&self) {
        lock(&self.state).stopping = true;
    }

    pub(crate) fn is_stopping(&self) -> bool {
        lock(&self.state).stopping
    }

    pub(crate) fn is_shutdown(&self) -> bool {
        lock(&self.state).shutdown
    }

    /// Epoch milliseconds of the last output byte, if any arrived.
    pub(crate) fn last_output_epoch_ms(&self) -> Option<u64> {
        let value = self.last_output_ms.load(Ordering::Relaxed);
        (value != 0).then_some(value)
    }

    /// The flusher sends whatever is left and exits.
    pub(crate) fn shutdown(&self) {
        lock(&self.state).shutdown = true;
        self.wake.notify_all();
    }

    /// Detaches the sink installed by `owner`; a stale owner is ignored.
    pub(crate) fn detach_owned(&self, owner: u64) {
        let mut state = lock(&self.state);
        if state.sink.is_some() && state.sink_owner == owner {
            state.sink = None;
        }
        drop(state);
        self.wake.notify_all();
    }

    #[cfg(test)]
    pub(crate) fn detach(&self) {
        self.detach_owned(0);
    }

    pub(crate) fn is_attached(&self) -> bool {
        lock(&self.state).sink.is_some()
    }

    /// Renderer acknowledgement: everything before `offset` was received.
    #[cfg(test)]
    pub(crate) fn ack(&self, offset: u64) {
        self.ack_owned(0, offset);
    }

    /// Acknowledgement from `owner`; ignored unless it owns the current sink.
    pub(crate) fn ack_owned(&self, owner: u64, offset: u64) {
        let mut state = lock(&self.state);
        if state.sink_owner != owner || state.sink.is_none() {
            return;
        }
        let bounded = offset.min(state.sent);
        if bounded > state.acked {
            state.acked = bounded;
            drop(state);
            self.wake.notify_all();
        }
    }

    /// Attaches `sink`, replaying from `from_offset` (what the renderer already has) and switching to
    /// live delivery under one lock, so no byte is duplicated or skipped between replay and live.
    /// Replaces a previous sink.
    #[cfg(test)]
    pub(crate) fn attach(&self, from_offset: u64, sink: Arc<dyn FrameSink>) -> Result<(), String> {
        self.attach_owned(from_offset, sink, 0)
    }

    pub(crate) fn attach_owned(
        &self,
        from_offset: u64,
        sink: Arc<dyn FrameSink>,
        owner: u64,
    ) -> Result<(), String> {
        let mut state = lock(&self.state);
        let from = from_offset.min(state.total);
        let ring_start = state.ring_start();
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let mut position = from;
        if position < ring_start {
            let aligned = state.align_to_char_boundary(ring_start);
            frames.push(gap_frame(position, aligned - position));
            self.stats.gaps.fetch_add(1, Ordering::Relaxed);
            position = aligned;
        }
        let frames_start = position;
        while position < state.total {
            let len = ((state.total - position) as usize).min(FRAME_MAX_PAYLOAD);
            let mut frame = Vec::with_capacity(9 + len);
            frame.push(TAG_OUTPUT);
            frame.extend_from_slice(&position.to_le_bytes());
            copy_ring(
                &state.ring,
                (position - ring_start) as usize,
                len,
                &mut frame,
            );
            frames.push(frame);
            position += len as u64;
        }
        if !state.cwd.is_empty() {
            frames.push(text_frame(TAG_CWD, &state.cwd));
        }
        // A finished session still replays and then reports CLOSED, even when its flusher already exited.
        let already_closed = state.closed;
        if already_closed {
            frames.push(text_frame(TAG_CLOSED, &state.closed_reason));
        }
        for frame in frames {
            let length = frame.len() as u64;
            sink.send(frame)?;
            self.stats.frames.fetch_add(1, Ordering::Relaxed);
            self.stats.bytes.fetch_add(length, Ordering::Relaxed);
        }
        // Bytes before the replay start are either already at the renderer or reported lost by the
        // GAP frame; only the replayed range is in flight.
        let replay_start = frames_start;
        state.sink = Some(sink);
        state.sink_owner = owner;
        state.sent = state.total;
        state.acked = replay_start.min(state.sent);
        state.cwd_dirty = false;
        state.closed_sent = already_closed;
        state.last_flush = Instant::now();
        drop(state);
        self.wake.notify_all();
        Ok(())
    }

    fn flush_loop(self: Arc<Self>) {
        let mut state = lock(&self.state);
        loop {
            if !state.has_work() {
                if state.shutdown {
                    return;
                }
                state = self
                    .wake
                    .wait(state)
                    .unwrap_or_else(|poison| poison.into_inner());
                continue;
            }
            // Coalesce: wait out the rest of the window unless a full frame is ready.
            let pending = state.total - state.sent;
            let since_flush = state.last_flush.elapsed();
            if pending < FRAME_MAX_PAYLOAD as u64
                && pending > 0
                && since_flush < COALESCE_WINDOW
                && !state.shutdown
                && !state.closed
            {
                let remaining = COALESCE_WINDOW - since_flush;
                state = self
                    .wake
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|poison| poison.into_inner())
                    .0;
                continue;
            }
            self.send_next(&mut state);
        }
    }

    /// Sends one frame (or control message) to the sink. Called with the state lock held so frame
    /// order matches state order; a failing sink is detached and output continues into the ring.
    fn send_next(&self, state: &mut State) {
        let Some(sink) = state.sink.clone() else {
            return;
        };
        let frame = if state.cwd_dirty {
            state.cwd_dirty = false;
            text_frame(TAG_CWD, &state.cwd)
        } else if state.sent < state.total {
            let ring_start = state.ring_start();
            if state.sent < ring_start {
                let aligned = state.align_to_char_boundary(ring_start);
                let lost = aligned - state.sent;
                let frame = gap_frame(state.sent, lost);
                self.stats.gaps.fetch_add(1, Ordering::Relaxed);
                state.sent = aligned;
                // Skipped bytes were never in flight: they must not eat into the send window.
                state.acked = (state.acked + lost).min(state.sent);
                frame
            } else {
                let len = ((state.total - state.sent) as usize).min(FRAME_MAX_PAYLOAD);
                let mut frame = Vec::with_capacity(9 + len);
                frame.push(TAG_OUTPUT);
                frame.extend_from_slice(&state.sent.to_le_bytes());
                copy_ring(
                    &state.ring,
                    (state.sent - ring_start) as usize,
                    len,
                    &mut frame,
                );
                state.sent += len as u64;
                state.last_flush = Instant::now();
                frame
            }
        } else if state.closed && !state.closed_sent {
            state.closed_sent = true;
            text_frame(TAG_CLOSED, &state.closed_reason)
        } else {
            return;
        };
        let length = frame.len() as u64;
        if sink.send(frame).is_err() {
            // Dead channel (the webview is gone). Stop sending; the ring keeps the output so a
            // later attach replays it.
            state.sink = None;
            return;
        }
        self.stats.frames.fetch_add(1, Ordering::Relaxed);
        self.stats.bytes.fetch_add(length, Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// Collects frames; optionally fails after `fail_after` successful sends.
    pub(crate) struct VecSink {
        pub(crate) frames: Mutex<Vec<Vec<u8>>>,
        pub(crate) fail_after: Option<usize>,
    }

    impl VecSink {
        pub(crate) fn new() -> Arc<Self> {
            Arc::new(Self {
                frames: Mutex::new(Vec::new()),
                fail_after: None,
            })
        }

        pub(crate) fn failing_after(count: usize) -> Arc<Self> {
            Arc::new(Self {
                frames: Mutex::new(Vec::new()),
                fail_after: Some(count),
            })
        }

        pub(crate) fn frames(&self) -> Vec<Vec<u8>> {
            self.frames.lock().expect("frames").clone()
        }
    }

    impl FrameSink for VecSink {
        fn send(&self, frame: Vec<u8>) -> Result<(), String> {
            let mut frames = self.frames.lock().expect("frames");
            if self.fail_after.is_some_and(|limit| frames.len() >= limit) {
                return Err("channel closed".into());
            }
            frames.push(frame);
            Ok(())
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    pub(crate) enum Decoded {
        Output(u64, Vec<u8>),
        Gap(u64, u64),
        Cwd(String),
        Closed(String),
    }

    pub(crate) fn decode(frame: &[u8]) -> Decoded {
        let u64_at = |at: usize| u64::from_le_bytes(frame[at..at + 8].try_into().expect("u64"));
        match frame[0] {
            TAG_OUTPUT => Decoded::Output(u64_at(1), frame[9..].to_vec()),
            TAG_GAP => Decoded::Gap(u64_at(1), u64_at(9)),
            TAG_CWD => Decoded::Cwd(String::from_utf8_lossy(&frame[1..]).into_owned()),
            TAG_CLOSED => Decoded::Closed(String::from_utf8_lossy(&frame[1..]).into_owned()),
            tag => panic!("unknown tag {tag}"),
        }
    }

    /// Waits until `condition` holds or panics after two seconds.
    pub(crate) fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// All output bytes in frame order, asserting contiguity.
    pub(crate) fn collect_output(sink: &VecSink) -> Vec<u8> {
        let mut expected = None;
        let mut bytes = Vec::new();
        for frame in sink.frames() {
            match decode(&frame) {
                Decoded::Output(offset, data) => {
                    if let Some(expected) = expected {
                        assert_eq!(offset, expected, "frames must be contiguous");
                    }
                    expected = Some(offset + data.len() as u64);
                    bytes.extend_from_slice(&data);
                }
                Decoded::Gap(offset, lost) => {
                    expected = Some(offset + lost);
                }
                _ => {}
            }
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    fn stream() -> Arc<TerminalStream> {
        TerminalStream::new(REPLAY_RING_BYTES)
    }

    #[test]
    fn first_byte_after_idle_flushes_immediately_without_waiting_for_the_window() {
        let stream = stream();
        let sink = VecSink::new();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.attach(0, sink.clone()).expect("attach");
        thread::sleep(COALESCE_WINDOW * 3);
        let started = Instant::now();
        stream.push(b"a");
        wait_for("echo frame", || !sink.frames().is_empty());
        assert!(
            started.elapsed() < COALESCE_WINDOW,
            "typing echo waited {:?}",
            started.elapsed()
        );
        assert_eq!(decode(&sink.frames()[0]), Decoded::Output(0, b"a".to_vec()));
        stream.shutdown();
        flusher.join().expect("flusher");
    }

    #[test]
    fn a_burst_of_small_reads_is_coalesced_into_few_ordered_frames() {
        let stream = stream();
        let sink = VecSink::new();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.attach(0, sink.clone()).expect("attach");
        thread::sleep(COALESCE_WINDOW * 2);
        let chunk = [b'x'; 4096];
        for _ in 0..50 {
            stream.push(&chunk);
        }
        wait_for("all output", || collect_output(&sink).len() == 50 * 4096);
        let frames = sink.frames().len();
        assert!(frames <= 8, "50 reads of 4 KiB produced {frames} frames");
        stream.shutdown();
        flusher.join().expect("flusher");
    }

    #[test]
    fn output_is_exactly_once_and_ordered_across_threads_and_sizes() {
        let stream = stream();
        let sink = VecSink::new();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.attach(0, sink.clone()).expect("attach");
        let mut expected = Vec::new();
        for index in 0..400u32 {
            let len = 1 + (index as usize * 977) % 9000;
            let chunk: Vec<u8> = (0..len)
                .map(|byte| ((byte as u32 + index) % 251) as u8)
                .collect();
            expected.extend_from_slice(&chunk);
            stream.push(&chunk);
            // Keep the ack window open so this test measures ordering, not backpressure.
            stream.ack(stream.total());
        }
        stream.finish(None, "done");
        wait_for("closed frame", || {
            stream.ack(stream.total());
            sink.frames()
                .last()
                .is_some_and(|frame| matches!(decode(frame), Decoded::Closed(_)))
        });
        stream.shutdown();
        flusher.join().expect("flusher");
        // Every frame carries the bytes at its stated offset (exactly once, in order); a gap may
        // only appear where the ring wrapped, and the last frame ends at the stream end.
        let mut next = 0u64;
        let mut outputs = 0;
        for frame in sink.frames() {
            match decode(&frame) {
                Decoded::Output(offset, data) => {
                    assert_eq!(offset, next, "no duplicate or reordered bytes");
                    assert_eq!(
                        &expected[offset as usize..offset as usize + data.len()],
                        &data[..]
                    );
                    next = offset + data.len() as u64;
                    outputs += 1;
                }
                Decoded::Gap(offset, lost) => {
                    assert_eq!(offset, next);
                    next = offset + lost;
                }
                Decoded::Closed(reason) => assert_eq!(reason, "done"),
                Decoded::Cwd(_) => {}
            }
        }
        assert!(outputs > 0);
        assert_eq!(next, expected.len() as u64);
    }

    #[test]
    fn closed_arrives_after_the_final_output_and_trailing_text() {
        let stream = stream();
        let sink = VecSink::new();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.attach(0, sink.clone()).expect("attach");
        stream.push(b"last line\r\n");
        stream.finish(Some("[exited 0]"), "exited");
        stream.shutdown();
        flusher.join().expect("flusher");
        let decoded: Vec<_> = sink.frames().iter().map(|frame| decode(frame)).collect();
        let closed_at = decoded
            .iter()
            .position(|frame| matches!(frame, Decoded::Closed(_)))
            .expect("closed frame");
        assert_eq!(closed_at, decoded.len() - 1, "CLOSED is the last frame");
        assert_eq!(collect_output(&sink), b"last line\r\n[exited 0]");
    }

    #[test]
    fn attach_replays_the_ring_then_continues_live_with_no_gap_or_duplicate() {
        let stream = stream();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.push(b"before attach ");
        let sink = VecSink::new();
        stream.attach(0, sink.clone()).expect("attach");
        stream.push(b"after attach");
        wait_for("live output", || collect_output(&sink).len() == 26);
        assert_eq!(collect_output(&sink), b"before attach after attach");
        stream.shutdown();
        flusher.join().expect("flusher");
    }

    #[test]
    fn re_attach_with_a_received_offset_replays_only_what_is_missing() {
        let stream = stream();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        let first = VecSink::new();
        stream.attach(0, first.clone()).expect("attach");
        stream.push(b"hello world");
        wait_for("first sink", || collect_output(&first).len() == 11);
        // The renderer only saw "hello " (6 bytes) before its surface reloaded.
        let second = VecSink::new();
        stream.attach(6, second.clone()).expect("re-attach");
        stream.push(b"!");
        wait_for("second sink", || collect_output(&second).len() == 6);
        assert_eq!(collect_output(&second), b"world!");
        // A fully caught-up renderer gets nothing replayed.
        let third = VecSink::new();
        stream.attach(12, third.clone()).expect("attach caught up");
        assert!(collect_output(&third).is_empty());
        stream.shutdown();
        flusher.join().expect("flusher");
    }

    #[test]
    fn a_renderer_that_was_away_longer_than_the_ring_gets_an_explicit_gap() {
        let stream = TerminalStream::new(FRAME_MAX_PAYLOAD);
        let chunk = vec![b'a'; FRAME_MAX_PAYLOAD];
        for _ in 0..3 {
            stream.push(&chunk);
        }
        let sink = VecSink::new();
        stream.attach(0, sink.clone()).expect("attach");
        let frames = sink.frames();
        assert_eq!(
            decode(&frames[0]),
            Decoded::Gap(0, 2 * FRAME_MAX_PAYLOAD as u64),
            "oldest bytes were dropped with an explicit marker"
        );
        assert_eq!(
            decode(&frames[1]),
            Decoded::Output(2 * FRAME_MAX_PAYLOAD as u64, chunk)
        );
    }

    #[test]
    fn replay_does_not_start_inside_a_utf8_sequence() {
        let stream = TerminalStream::new(FRAME_MAX_PAYLOAD);
        // Filler, then 3-byte characters so the ring boundary lands inside one.
        let mut data = vec![b'.'; FRAME_MAX_PAYLOAD - 1];
        data.extend("日本語".as_bytes());
        stream.push(&data);
        let sink = VecSink::new();
        stream.attach(0, sink.clone()).expect("attach");
        let frames: Vec<_> = sink.frames().iter().map(|frame| decode(frame)).collect();
        let Decoded::Gap(0, lost) = &frames[0] else {
            panic!("expected a gap first, got {:?}", frames[0]);
        };
        let Decoded::Output(offset, bytes) = &frames[1] else {
            panic!("expected output after the gap");
        };
        assert_eq!(*offset, *lost);
        assert!(
            std::str::from_utf8(bytes).is_ok(),
            "replay must start on a character boundary"
        );
    }

    #[test]
    fn a_slow_consumer_bounds_memory_and_gets_a_gap_instead_of_blocking_the_reader() {
        let stream = TerminalStream::new(2 * SEND_WINDOW_BYTES as usize);
        let sink = VecSink::new();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.attach(0, sink.clone()).expect("attach");
        // Never ack: the window fills at SEND_WINDOW_BYTES and the reader must still run freely.
        let chunk = vec![b'z'; 32 * 1024];
        let started = Instant::now();
        let mut pushed = 0;
        while pushed < SEND_WINDOW_BYTES as usize * 3 / 2 {
            stream.push(&chunk);
            pushed += chunk.len();
        }
        wait_for("window to fill", || {
            collect_output(&sink).len() as u64 >= SEND_WINDOW_BYTES
        });
        // Far more output than the ring holds: the unsent head is overwritten.
        while pushed < SEND_WINDOW_BYTES as usize * 6 {
            stream.push(&chunk);
            pushed += chunk.len();
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "reader was blocked by a stalled consumer"
        );
        let sent_before = sink.frames().len();
        thread::sleep(COALESCE_WINDOW * 4);
        assert_eq!(
            sink.frames().len(),
            sent_before,
            "nothing more is sent while the window is full"
        );
        // Acking opens the window; the skipped range arrives as one explicit GAP.
        stream.ack(stream.total());
        wait_for("gap after ack", || {
            sink.frames()
                .iter()
                .any(|frame| matches!(decode(frame), Decoded::Gap(_, _)))
        });
        wait_for("tail delivered", || {
            stream.ack(stream.total());
            let frames = sink.frames();
            matches!(decode(frames.last().expect("frame")), Decoded::Output(offset, ref data)
                if offset + data.len() as u64 == stream.total())
        });
        assert!(stream.stats.gaps.load(Ordering::Relaxed) >= 1);
        stream.shutdown();
        flusher.join().expect("flusher");
    }

    #[test]
    fn a_dead_channel_is_detached_and_output_keeps_flowing_into_the_ring() {
        let stream = stream();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        let dying = VecSink::failing_after(1);
        stream.attach(0, dying.clone()).expect("attach");
        stream.push(b"one");
        wait_for("first frame", || dying.frames().len() == 1);
        thread::sleep(COALESCE_WINDOW * 2);
        stream.push(b"two");
        wait_for("detach after send error", || !stream.is_attached());
        stream.push(b"three");
        assert_eq!(stream.total(), 11);
        // A new renderer attaches later and receives everything it missed, from the ring.
        let fresh = VecSink::new();
        stream.attach(3, fresh.clone()).expect("re-attach");
        assert_eq!(collect_output(&fresh), b"twothree");
        stream.shutdown();
        flusher.join().expect("flusher");
    }

    #[test]
    fn cwd_changes_are_ordered_control_frames_and_unchanged_cwd_is_not_resent() {
        let stream = stream();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        let sink = VecSink::new();
        stream.set_cwd(r"C:\dev");
        stream.attach(0, sink.clone()).expect("attach");
        assert_eq!(decode(&sink.frames()[0]), Decoded::Cwd(r"C:\dev".into()));
        stream.set_cwd(r"C:\dev");
        stream.set_cwd(r"C:\dev\sub");
        wait_for("cwd frame", || sink.frames().len() == 2);
        thread::sleep(COALESCE_WINDOW * 2);
        assert_eq!(sink.frames().len(), 2, "same cwd is deduplicated");
        assert_eq!(
            decode(&sink.frames()[1]),
            Decoded::Cwd(r"C:\dev\sub".into())
        );
        stream.shutdown();
        flusher.join().expect("flusher");
    }

    #[test]
    fn attaching_to_a_finished_session_replays_and_then_reports_closed() {
        let stream = stream();
        stream.push(b"final");
        stream.finish(None, "exited");
        let flusher = stream.spawn_flusher().expect("flusher thread");
        let sink = VecSink::new();
        stream.attach(0, sink.clone()).expect("attach");
        stream.shutdown();
        flusher.join().expect("flusher");
        let decoded: Vec<_> = sink.frames().iter().map(|frame| decode(frame)).collect();
        assert_eq!(decoded[0], Decoded::Output(0, b"final".to_vec()));
        assert_eq!(decoded.last(), Some(&Decoded::Closed("exited".into())));
    }

    #[test]
    fn replay_larger_than_one_frame_is_split_and_contiguous() {
        let stream = stream();
        let data: Vec<u8> = (0..200_000u32).map(|value| (value % 253) as u8).collect();
        stream.push(&data);
        let sink = VecSink::new();
        stream.attach(0, sink.clone()).expect("attach");
        assert!(sink.frames().len() >= 4);
        assert_eq!(collect_output(&sink), data);
    }

    #[test]
    fn wait_delivered_returns_only_after_the_closed_frame_was_sent() {
        let stream = stream();
        let sink = VecSink::new();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.attach(0, sink.clone()).expect("attach");
        stream.push(b"tail");
        stream.finish(None, "stopped");
        stream.shutdown();
        stream.wait_delivered(Duration::from_secs(2));
        let decoded: Vec<_> = sink.frames().iter().map(|frame| decode(frame)).collect();
        assert_eq!(decoded.last(), Some(&Decoded::Closed("stopped".into())));
        flusher.join().expect("flusher");
    }

    #[test]
    fn wait_delivered_does_not_hang_without_a_sink() {
        let stream = stream();
        stream.push(b"x");
        stream.finish(None, "stopped");
        let started = Instant::now();
        stream.wait_delivered(Duration::from_secs(5));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "no sink means nothing can be delivered"
        );
    }

    #[test]
    fn a_full_send_window_never_loses_the_tail_or_closed_at_shutdown() {
        let stream = TerminalStream::new(2 * SEND_WINDOW_BYTES as usize);
        let sink = VecSink::new();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.attach(0, sink.clone()).expect("attach");
        let chunk = vec![b'w'; 32 * 1024];
        let mut pushed = 0usize;
        while pushed < SEND_WINDOW_BYTES as usize * 3 / 2 {
            stream.push(&chunk);
            pushed += chunk.len();
        }
        wait_for("window to fill", || {
            collect_output(&sink).len() as u64 >= SEND_WINDOW_BYTES
        });
        // Never acknowledge: closing must still flush everything and then CLOSED.
        stream.finish(None, "done");
        stream.shutdown();
        flusher.join().expect("flusher");
        assert_eq!(
            collect_output(&sink).len(),
            pushed,
            "the tail beyond the window was delivered"
        );
        assert_eq!(
            decode(sink.frames().last().expect("frame")),
            Decoded::Closed("done".into())
        );
    }

    #[test]
    fn a_stale_owner_cannot_detach_or_ack_a_newer_sink() {
        let stream = stream();
        let first = VecSink::new();
        let second = VecSink::new();
        stream.attach_owned(0, first, 1).expect("attach 1");
        stream.attach_owned(0, second, 2).expect("attach 2");
        stream.detach_owned(1);
        assert!(
            stream.is_attached(),
            "detach by the replaced owner is ignored"
        );
        stream.push(b"abc");
        stream.ack_owned(1, 3);
        assert_eq!(lock(&stream.state).acked, 0, "stale ack is ignored");
        stream.detach_owned(2);
        assert!(!stream.is_attached());
    }

    #[test]
    fn attaching_after_close_and_flusher_exit_replays_then_closed() {
        let stream = stream();
        let flusher = stream.spawn_flusher().expect("flusher thread");
        stream.push(b"final");
        stream.finish(Some("[bye]"), "exited");
        stream.shutdown();
        flusher
            .join()
            .expect("flusher exited with no sink attached");
        let sink = VecSink::new();
        stream.attach(0, sink.clone()).expect("attach after drain");
        let decoded: Vec<_> = sink.frames().iter().map(|frame| decode(frame)).collect();
        assert_eq!(decoded.last(), Some(&Decoded::Closed("exited".into())));
        assert_eq!(collect_output(&sink), b"final[bye]");
        let closed_frames = decoded
            .iter()
            .filter(|frame| matches!(frame, Decoded::Closed(_)))
            .count();
        assert_eq!(closed_frames, 1);
    }

    #[test]
    fn nothing_follows_closed() {
        let stream = stream();
        stream.push(b"a");
        stream.finish(None, "x");
        stream.push(b"late");
        assert_eq!(stream.total(), 1, "output after CLOSED is ignored");
    }

    #[test]
    fn gap_bytes_do_not_count_as_in_flight() {
        let stream = TerminalStream::new(FRAME_MAX_PAYLOAD);
        let sink = VecSink::new();
        stream.push(&vec![b'a'; FRAME_MAX_PAYLOAD * 3]);
        stream.attach(0, sink).expect("attach");
        // Attach reported a GAP for the dropped head; only the replayed ring is unacknowledged.
        let state = lock(&stream.state);
        assert_eq!(state.inflight(), FRAME_MAX_PAYLOAD as u64);
    }

    #[test]
    fn a_gap_sent_while_live_does_not_consume_the_send_window() {
        let stream = TerminalStream::new(FRAME_MAX_PAYLOAD);
        let sink = VecSink::new();
        stream.attach(0, sink).expect("attach");
        // No flusher: the ring wraps far past the sink before anything is sent.
        stream.push(&vec![b'a'; SEND_WINDOW_BYTES as usize * 2]);
        let mut state = lock(&stream.state);
        stream.send_next(&mut state);
        assert_eq!(stream.stats.gaps.load(Ordering::Relaxed), 1);
        assert_eq!(state.inflight(), 0, "skipped bytes are not in flight");
        assert!(
            state.has_work(),
            "output follows the gap without another ack"
        );
    }

    #[test]
    fn ack_is_clamped_and_never_moves_backwards() {
        let stream = stream();
        let sink = VecSink::new();
        stream.attach(0, sink).expect("attach");
        stream.push(b"abc");
        stream.ack(10_000);
        stream.ack(1);
        let state = lock(&stream.state);
        assert!(state.acked <= state.sent);
    }
}
