//! Live figures of the relays, for the consoles: the control server's own
//! relays (written by the running server) and each edge's (from its
//! heartbeat). Only totals per relay: no figures per account or per client.

use palveni_connect_proto::api::{RelayTier, TierClients};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

/// The `source` of the control server's own relays; edges use their id.
pub const LOCAL: &str = "local";
/// How often the control server records its own figures.
pub const REPORT_EVERY_SECS: u64 = 10;
/// Figures older than this mean the process is not running (or not
/// reporting) any more.
pub const FRESH_SECS: u64 = 45;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelayStatus {
    pub source: String,
    pub version: Option<String>,
    /// When the process started (Unix seconds).
    pub started_at: Option<u64>,
    pub reported_at: u64,
    /// `None` when the process runs no relay of that tier.
    pub signal_clients: Option<u64>,
    pub data_clients: Option<u64>,
    /// Edges only: round trip of their heartbeat to the control server.
    pub control_rtt_ms: Option<u64>,
}

impl RelayStatus {
    /// Clients per tier the process runs.
    pub fn clients(&self) -> Vec<TierClients> {
        [
            (RelayTier::Signal, self.signal_clients),
            (RelayTier::Data, self.data_clients),
        ]
        .into_iter()
        .filter_map(|(tier, clients)| clients.map(|clients| TierClients { tier, clients }))
        .collect()
    }

    /// Takes the per-tier counts from a report.
    pub fn set_clients(&mut self, clients: &[TierClients]) {
        for entry in clients {
            match entry.tier {
                RelayTier::Signal => self.signal_clients = Some(entry.clients),
                RelayTier::Data => self.data_clients = Some(entry.clients),
            }
        }
    }

    pub fn fresh(&self, now: u64) -> bool {
        now.saturating_sub(self.reported_at) <= FRESH_SECS
    }
}

pub fn record(c: &Connection, status: &RelayStatus) -> Result<()> {
    c.execute(
        "INSERT INTO relay_status (source, version, started_at, reported_at, signal_clients,
                                   data_clients, control_rtt_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (source) DO UPDATE SET
            version = excluded.version, started_at = excluded.started_at,
            reported_at = excluded.reported_at, signal_clients = excluded.signal_clients,
            data_clients = excluded.data_clients, control_rtt_ms = excluded.control_rtt_ms",
        params![
            status.source,
            status.version,
            status.started_at,
            status.reported_at,
            status.signal_clients,
            status.data_clients,
            status.control_rtt_ms
        ],
    )?;
    Ok(())
}

pub fn get(c: &Connection, source: &str) -> Result<Option<RelayStatus>> {
    Ok(c.query_row(
        "SELECT source, version, started_at, reported_at, signal_clients, data_clients,
                control_rtt_ms
         FROM relay_status WHERE source = ?1",
        [source],
        |row| {
            Ok(RelayStatus {
                source: row.get(0)?,
                version: row.get(1)?,
                started_at: row.get(2)?,
                reported_at: row.get(3)?,
                signal_clients: row.get(4)?,
                data_clients: row.get(5)?,
                control_rtt_ms: row.get(6)?,
            })
        },
    )
    .optional()?)
}

pub fn remove(c: &Connection, source: &str) -> Result<()> {
    c.execute("DELETE FROM relay_status WHERE source = ?1", [source])?;
    Ok(())
}
