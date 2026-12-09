//! Tunnel protocol between a client app and a home node.
//!
//! One QUIC connection per (client device, node). The first bidirectional
//! stream is the control stream: the client sends [`ClientFrame::Hello`] with
//! its grant and waits for [`NodeFrame::Welcome`]; later it sends
//! [`ClientFrame::Renew`] before the grant expires. Every further
//! bidirectional stream carries one TCP connection: the client sends
//! [`ClientFrame::Open`], the node answers [`NodeFrame::Opened`] and then
//! both sides copy raw bytes until either side finishes.
//!
//! A stream may instead carry one request about the node lock
//! ([`ClientFrame::LockStatus`], [`ClientFrame::SetLock`],
//! [`ClientFrame::ChangeLock`]), answered with [`NodeFrame::LockState`] or a
//! refusal. Nodes from before these requests refuse such a stream with
//! [`RefusalCode::Protocol`] and keep the tunnel open.
//!
//! Frames are a big-endian `u32` length followed by that many bytes of JSON.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::identity::EndpointKey;

/// ALPN of the tunnel protocol; bump the suffix for incompatible changes.
pub const ALPN: &[u8] = b"palveni-connect/tunnel/1";
pub const MAX_FRAME_LEN: usize = 16 * 1024;

/// QUIC application close codes used by the node.
pub mod close {
    pub const NORMAL: u32 = 0;
    pub const INVALID_GRANT: u32 = 1;
    pub const GRANT_EXPIRED: u32 = 2;
    pub const REVOKED: u32 = 3;
    pub const PROTOCOL: u32 = 4;
    pub const SHUTDOWN: u32 = 5;
    pub const UNENROLLED: u32 = 6;
    /// The node lock changed and this device's certificates no longer
    /// admit it.
    pub const LOCK_CHANGED: u32 = 7;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ClientFrame {
    Hello {
        grant: String,
        version: String,
        /// Device certificates for locked nodes ([`crate::cert`]); ignored
        /// by nodes without the lock.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        certificates: Vec<String>,
    },
    Renew {
        grant: String,
    },
    Open {
        service: String,
    },
    /// On a stream of its own: the node's lock state.
    LockStatus,
    /// On a stream of its own: the first lock of an unlocked node. Accepted
    /// only from a device whose grant says it is the owner's, within
    /// [`crate::lock::FIRST_LOCK_WINDOW_SECS`] of enrolling with a code.
    SetLock {
        keys: Vec<EndpointKey>,
    },
    /// On a stream of its own: a [`crate::lock::LockChange`] token signed by
    /// a current lock key.
    ChangeLock {
        change: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NodeFrame {
    Welcome {
        expires_at: u64,
        node_time: u64,
    },
    Renewed {
        expires_at: u64,
    },
    Opened,
    Refused {
        code: RefusalCode,
        message: String,
    },
    /// The answer to a lock request.
    LockState {
        /// Lock keys the node trusts; empty while it is not locked.
        keys: Vec<EndpointKey>,
        /// Goes up with every change, so a signed change names the state it
        /// replaces.
        generation: u64,
        /// While the node is unlocked and accepts its first lock from its
        /// owner's device: until when (node clock, Unix seconds).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first_lock_until: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalCode {
    InvalidGrant,
    Expired,
    Revoked,
    UnknownService,
    ServiceNotGranted,
    /// The owner has no relay allowance and the tunnel has no direct path yet.
    DirectPathRequired,
    /// The node is locked and no certificate from the owner covers this device.
    NotCertified,
    TargetUnreachable,
    Protocol,
    /// Lock requests: only the node's owner may set its first lock.
    NotOwner,
    /// Lock requests: the node is locked already; change it with a request
    /// signed by a current lock key.
    AlreadyLocked,
    /// Lock requests: the node no longer accepts a first lock over a tunnel
    /// (the time after enrolling with a code has passed, or it enrolled
    /// another way); lock it on the node itself.
    FirstLockClosed,
    /// Lock requests: the signed change does not verify, is stale, expired
    /// or names another node.
    BadLockChange,
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("stream I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame of {0} bytes exceeds the limit")]
    TooLarge(usize),
    #[error("frame is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

pub fn encode_frame<T: Serialize>(frame: &T) -> Result<Vec<u8>, FrameError> {
    let body = serde_json::to_vec(frame)?;
    let len = u32::try_from(body.len())
        .ok()
        .filter(|&len| len as usize <= MAX_FRAME_LEN)
        .ok_or(FrameError::TooLarge(body.len()))?;
    let mut buffer = Vec::with_capacity(4 + body.len());
    buffer.extend_from_slice(&len.to_be_bytes());
    buffer.extend_from_slice(&body);
    Ok(buffer)
}

pub async fn write_frame<W, T>(writer: &mut W, frame: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let buffer = encode_frame(frame)?;
    writer.write_all(&buffer).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len = [0u8; 4];
    reader.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        let sent = ClientFrame::Open {
            service: "navidrome".into(),
        };
        write_frame(&mut a, &sent).await.unwrap();
        let received: ClientFrame = read_frame(&mut b).await.unwrap();
        assert_eq!(received, sent);

        let refused = NodeFrame::Refused {
            code: RefusalCode::DirectPathRequired,
            message: "x".into(),
        };
        write_frame(&mut b, &refused).await.unwrap();
        let received: NodeFrame = read_frame(&mut a).await.unwrap();
        assert_eq!(received, refused);
        let json = serde_json::to_string(&NodeFrame::Welcome {
            expires_at: 1,
            node_time: 2,
        })
        .unwrap();
        assert_eq!(json, r#"{"type":"welcome","expiresAt":1,"nodeTime":2}"#);
    }

    #[test]
    fn lock_frames_are_new_stream_requests() {
        assert_eq!(
            serde_json::to_string(&ClientFrame::LockStatus).unwrap(),
            r#"{"type":"lockStatus"}"#
        );
        let key = crate::SecretIdentity::from_secret_bytes(&[3; 32]).public();
        let state = NodeFrame::LockState {
            keys: vec![key],
            generation: 2,
            first_lock_until: None,
        };
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(json["type"], "lockState");
        assert!(json.get("firstLockUntil").is_none());
        assert_eq!(
            serde_json::to_value(RefusalCode::FirstLockClosed).unwrap(),
            "first_lock_closed"
        );
        // Each is a request of its own, never mistaken for an `open`.
        assert!(matches!(
            serde_json::from_str::<ClientFrame>(r#"{"type":"setLock","keys":[]}"#),
            Ok(ClientFrame::SetLock { .. })
        ));
    }

    #[tokio::test]
    async fn oversized_frames_are_rejected_before_allocation() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&(u32::MAX).to_be_bytes()).await.unwrap();
        assert!(matches!(
            read_frame::<_, ClientFrame>(&mut b).await,
            Err(FrameError::TooLarge(_))
        ));
        let huge = ClientFrame::Hello {
            grant: "x".repeat(MAX_FRAME_LEN),
            version: String::new(),
            certificates: Vec::new(),
        };
        assert!(matches!(
            write_frame(&mut a, &huge).await,
            Err(FrameError::TooLarge(_))
        ));
    }
}
