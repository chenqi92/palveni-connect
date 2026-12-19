//! Count service payload once, at the QUIC stream, in either direction.
//! Inspect the selected path on each transfer because a connection may
//! switch between direct and relayed many times during a single download.
//! Handshakes, probes, framing, and retransmissions do not count.

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll};

use iroh::endpoint::Connection;
use palveni_connect_proto::api::{RelayQuota, RelayUsage};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Default)]
pub(super) struct Meter {
    active: AtomicBool,
    blocked: AtomicBool,
    usage: Mutex<RelayUsage>,
}

impl Meter {
    pub fn usage(&self) -> RelayUsage {
        *self.usage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn apply(&self, quota: RelayQuota) {
        let mut usage = self.usage.lock().unwrap_or_else(PoisonError::into_inner);
        if usage.meter != quota.meter {
            *usage = RelayUsage {
                meter: quota.meter,
                bytes: 0,
            };
        }
        self.active.store(quota.meter != 0, Ordering::Relaxed);
        self.blocked.store(quota.blocked, Ordering::Relaxed);
    }

    pub fn blocked(&self) -> bool {
        self.blocked.load(Ordering::Relaxed)
    }

    fn record(&self, connection: &Connection, count: usize) {
        if count == 0 || !self.active.load(Ordering::Relaxed) {
            return;
        }
        if connection
            .paths()
            .iter()
            .any(|path| path.is_selected() && path.is_relay())
        {
            let mut usage = self.usage.lock().unwrap_or_else(PoisonError::into_inner);
            if usage.meter != 0 {
                usage.bytes = usage.bytes.saturating_add(count as u64);
            }
        }
    }
}

pub(super) struct Metered<'a, T> {
    pub inner: T,
    pub connection: &'a Connection,
    pub meter: &'a Meter,
}

impl<T: AsyncRead + Unpin> AsyncRead for Metered<'_, T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        self.meter
            .record(self.connection, buf.filled().len() - before);
        result
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Metered<'_, T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = result {
            self.meter.record(self.connection, n);
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
