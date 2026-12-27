//! Per-connection outgoing frame queue (Milestone 86).
//!
//! Every host ([`crate::NetHost`], [`crate::GameServer`], [`crate::MatchmakerServer`]) hands
//! its frames to an [`Outbox`] and one writer thread per connection puts them on the wire. A
//! peer that reads slowly, or not at all, therefore never blocks the thread that seals ticks.
//! The queue is bounded: a peer that falls [`MAX_QUEUED_BYTES`] behind is cut off, and can
//! come back through the ordinary rejoin.

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::protocol::{NetMessage, is_transient_io, to_payload, write_frame};

/// A peer this far behind is dropped. Room for several full catch-up frames.
const MAX_QUEUED_BYTES: usize = 64 * 1024 * 1024;

/// How long a connection being closed may still take to receive what was queued for it.
pub(crate) const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// How long a connection whose last frame is out waits for the peer to hang up first. Closing
/// with input unread resets the line, and the reset can overtake the reason for closing.
const HANG_UP_GRACE: Duration = Duration::from_millis(500);

/// Answer a connection there is no room for with `msg` and nothing more. Runs on the accepting
/// thread, so it gives the peer only a moment; that also slows a flood down.
pub(crate) fn turn_away(sock: &TcpStream, msg: &NetMessage) {
    let Ok(payload) = to_payload(msg) else {
        return;
    };
    let _ = sock.set_write_timeout(Some(Duration::from_millis(100)));
    if write_frame(sock, &payload).is_err() || sock.shutdown(Shutdown::Write).is_err() {
        return;
    }
    // Take in the hello that is on its way: closing with it unread would reset the line.
    let _ = sock.set_read_timeout(Some(Duration::from_millis(50)));
    let _ = { sock }.read(&mut [0u8; 4096]);
}

#[derive(Default)]
struct Queue {
    frames: VecDeque<Arc<Vec<u8>>>,
    bytes: usize,
    /// Set by [`Outbox::finish`]: no new frames, close once the queue is empty or at this time.
    close_by: Option<Instant>,
    dead: bool,
}

struct Inner {
    queue: Mutex<Queue>,
    wake: Condvar,
    sock: TcpStream,
}

/// Handle to one connection's queue; clones share it. The writer thread ends only after
/// [`Self::finish`] or [`Self::kill`] (or a write error).
#[derive(Clone)]
pub(crate) struct Outbox {
    inner: Arc<Inner>,
}

impl Outbox {
    /// `sock` must be blocking and have a write timeout.
    pub(crate) fn new(sock: TcpStream) -> Self {
        Self {
            inner: Arc::new(Inner {
                queue: Mutex::new(Queue::default()),
                wake: Condvar::new(),
                sock,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.inner.queue.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Queue one frame payload. Never blocks on the network.
    pub(crate) fn push(&self, payload: Arc<Vec<u8>>) {
        let mut queue = self.lock();
        if queue.dead || queue.close_by.is_some() {
            return;
        }
        if queue.bytes + payload.len() > MAX_QUEUED_BYTES {
            drop(queue);
            self.kill();
            return;
        }
        queue.bytes += payload.len();
        queue.frames.push_back(payload);
        self.inner.wake.notify_all();
    }

    /// Send what is queued (for at most `grace`), then close the socket.
    pub(crate) fn finish(&self, grace: Duration) {
        let by = Instant::now() + grace;
        {
            let mut queue = self.lock();
            if queue.dead || queue.close_by.is_some_and(|old| old <= by) {
                return;
            }
            queue.close_by = Some(by);
            self.inner.wake.notify_all();
        }
        // A write to a peer that reads nothing sits in the kernel for its whole timeout and
        // sees no deadline; only closing the socket ends it.
        let late = self.clone();
        let _ = thread::Builder::new().name("net-close".into()).spawn(move || {
            let mut queue = late.lock();
            while !queue.dead {
                let left = by.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    drop(queue);
                    late.kill();
                    return;
                }
                queue = late.inner.wake.wait_timeout(queue, left).unwrap_or_else(|err| err.into_inner()).0;
            }
        });
    }

    /// Close the socket now and drop what is queued.
    pub(crate) fn kill(&self) {
        let mut queue = self.lock();
        queue.dead = true;
        queue.frames.clear();
        queue.bytes = 0;
        let _ = self.inner.sock.shutdown(Shutdown::Both);
        self.inner.wake.notify_all();
    }

    /// The connection was cut (by [`Self::kill`], a write error or a full queue).
    pub(crate) fn is_dead(&self) -> bool {
        self.lock().dead
    }

    /// Writer thread body.
    pub(crate) fn run(&self) {
        loop {
            let payload = {
                let mut queue = self.lock();
                loop {
                    if queue.dead {
                        return;
                    }
                    if let Some(payload) = queue.frames.pop_front() {
                        queue.bytes -= payload.len();
                        break payload;
                    }
                    if let Some(by) = queue.close_by {
                        drop(queue);
                        self.hang_up(by);
                        self.kill();
                        return;
                    }
                    queue = self.inner.wake.wait(queue).unwrap_or_else(|err| err.into_inner());
                }
            };
            if self.write(&payload).is_err() {
                self.kill();
                return;
            }
        }
    }

    /// Everything is written: end our side, then swallow what the peer still sends until it has
    /// read the end and hangs up too.
    fn hang_up(&self, by: Instant) {
        if self.inner.sock.shutdown(Shutdown::Write).is_err() {
            return;
        }
        let by = by.min(Instant::now() + HANG_UP_GRACE);
        let mut sink = [0u8; 4096];
        while let Some(left) = by.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
            let _ = self.inner.sock.set_read_timeout(Some(left.min(Duration::from_millis(100))));
            match (&self.inner.sock).read(&mut sink) {
                Ok(0) => return,
                Err(err) if !is_transient_io(&err) => return,
                Ok(_) | Err(_) => {}
            }
            if self.is_dead() {
                return;
            }
        }
    }

    fn write(&self, payload: &[u8]) -> io::Result<()> {
        let len = u32::try_from(payload.len())
            .map_err(|_| io::Error::new(ErrorKind::InvalidData, "frame length does not fit in u32"))?;
        self.write_all(&len.to_be_bytes())?;
        self.write_all(payload)
    }

    /// `write_all` that also gives up when the connection is killed or its close grace is over.
    fn write_all(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            {
                let queue = self.lock();
                if queue.dead || queue.close_by.is_some_and(|by| Instant::now() >= by) {
                    return Err(ErrorKind::TimedOut.into());
                }
            }
            match (&self.inner.sock).write(bytes) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => bytes = &bytes[n..],
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::TcpListener;

    use super::*;

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        near.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        (near, listener.accept().unwrap().0)
    }

    #[test]
    fn finish_delivers_the_queue_then_closes() {
        let (near, mut far) = pair();
        let outbox = Outbox::new(near);
        outbox.push(Arc::new(b"one".to_vec()));
        outbox.push(Arc::new(b"two".to_vec()));
        outbox.finish(CLOSE_GRACE);
        outbox.push(Arc::new(b"late".to_vec()));
        let writer = outbox.clone();
        let handle = thread::spawn(move || writer.run());
        let mut got = Vec::new();
        far.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"\0\0\0\x03one\0\0\0\x03two");
        handle.join().unwrap();
    }

    /// The peer keeps talking while it is told to go. Unread input must not turn the close into
    /// a reset that eats the reason.
    #[test]
    fn the_last_words_reach_a_peer_that_is_still_sending() {
        for _ in 0..20 {
            let (near, mut far) = pair();
            let outbox = Outbox::new(near);
            for _ in 0..50 {
                far.write_all(&[7u8; 1024]).unwrap();
            }
            outbox.push(Arc::new(b"why".to_vec()));
            outbox.finish(CLOSE_GRACE);
            let writer = outbox.clone();
            drop(outbox);
            let handle = thread::spawn(move || writer.run());
            thread::sleep(Duration::from_millis(5));
            let mut got = Vec::new();
            far.read_to_end(&mut got).unwrap();
            assert_eq!(got, b"\0\0\0\x03why");
            drop(far);
            handle.join().unwrap();
        }
    }

    #[test]
    fn a_peer_that_never_reads_is_cut_off_and_push_never_blocks() {
        let (near, _far) = pair();
        let outbox = Outbox::new(near);
        let writer = outbox.clone();
        let handle = thread::spawn(move || writer.run());
        let frame = Arc::new(vec![0u8; 1024 * 1024]);
        let start = Instant::now();
        for _ in 0..100 {
            outbox.push(Arc::clone(&frame));
        }
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        assert!(outbox.is_dead(), "100 MiB behind");
        handle.join().unwrap();
    }

    #[test]
    fn closing_does_not_wait_for_a_write_the_peer_never_takes() {
        let (near, _far) = pair();
        let outbox = Outbox::new(near);
        let writer = outbox.clone();
        let handle = thread::spawn(move || writer.run());
        outbox.push(Arc::new(vec![0u8; 32 * 1024 * 1024]));
        thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        outbox.finish(Duration::from_millis(200));
        handle.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    }
}
