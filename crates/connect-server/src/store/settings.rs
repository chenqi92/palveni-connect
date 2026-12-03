//! Operator settings that can change at runtime.
//!
//! Defaults are the conservative choice: registration closed (sign-up only
//! with a channel's invite code), the data relay switched off, and when it
//! is switched on, only for accounts allowed on their own or by their
//! registration channel. The web console, where the configuration allows
//! it at all, is closed until opened for a while on the server itself.

use palveni_connect_proto::api::{RegistrationMode, Settings, SettingsPatch};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

const REGISTRATION: &str = "registration";
const DATA_RELAY_ENABLED: &str = "data_relay_enabled";
const DATA_RELAY_OPEN_TO_ALL: &str = "data_relay_open_to_all";
const WEB_CONSOLE_UNTIL: &str = "web_console_until";

fn get(c: &Connection, key: &str) -> Result<Option<String>> {
    Ok(
        c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?,
    )
}

fn set(c: &Connection, key: &str, value: &str) -> Result<()> {
    c.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn load(c: &Connection) -> Result<Settings> {
    let flag = |key| -> Result<bool> { Ok(get(c, key)?.as_deref() == Some("1")) };
    Ok(Settings {
        registration: match get(c, REGISTRATION)?.as_deref() {
            Some("open") => RegistrationMode::Open,
            _ => RegistrationMode::Closed,
        },
        data_relay_enabled: flag(DATA_RELAY_ENABLED)?,
        data_relay_open_to_all: flag(DATA_RELAY_OPEN_TO_ALL)?,
        web_console_until: web_console_until(c)?,
    })
}

/// Until when the web console is open (Unix seconds), if it was opened.
/// The time may have passed already; see [`web_console_open`].
pub fn web_console_until(c: &Connection) -> Result<Option<u64>> {
    Ok(get(c, WEB_CONSOLE_UNTIL)?.and_then(|value| value.parse().ok()))
}

/// Whether the web console is open at `now` (the configuration must allow
/// it as well).
pub fn web_console_open(c: &Connection, now: u64) -> Result<bool> {
    Ok(web_console_until(c)?.is_some_and(|until| now < until))
}

/// Opens the web console until `until`, or closes it.
pub fn set_web_console_until(c: &Connection, until: Option<u64>) -> Result<()> {
    match until {
        Some(until) => set(c, WEB_CONSOLE_UNTIL, &until.to_string()),
        None => {
            c.execute("DELETE FROM settings WHERE key = ?1", [WEB_CONSOLE_UNTIL])?;
            Ok(())
        }
    }
}

/// Forgets an opening that has run out. Returns whether one did, so the
/// caller records it once, however many processes look at the same time.
pub fn expire_web_console(c: &Connection, now: u64) -> Result<Option<u64>> {
    let until = web_console_until(c)?;
    let Some(until) = until.filter(|until| *until <= now) else {
        return Ok(None);
    };
    let removed = c.execute(
        "DELETE FROM settings WHERE key = ?1 AND value = ?2",
        params![WEB_CONSOLE_UNTIL, until.to_string()],
    )?;
    Ok((removed == 1).then_some(until))
}

pub fn apply(c: &Connection, patch: &SettingsPatch) -> Result<Settings> {
    let flag = |on: bool| if on { "1" } else { "0" };
    if let Some(mode) = patch.registration {
        let value = match mode {
            RegistrationMode::Open => "open",
            RegistrationMode::Closed => "closed",
        };
        set(c, REGISTRATION, value)?;
    }
    if let Some(on) = patch.data_relay_enabled {
        set(c, DATA_RELAY_ENABLED, flag(on))?;
    }
    if let Some(on) = patch.data_relay_open_to_all {
        set(c, DATA_RELAY_OPEN_TO_ALL, flag(on))?;
    }
    load(c)
}
