//! Operator settings that can change at runtime.
//!
//! Defaults are the conservative choice: registration closed (sign-up only
//! with a channel's invite code), the data relay switched off, and when it
//! is switched on, only for accounts allowed on their own or by their
//! registration channel.

use palveni_connect_proto::api::{RegistrationMode, Settings, SettingsPatch};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

const REGISTRATION: &str = "registration";
const DATA_RELAY_ENABLED: &str = "data_relay_enabled";
const DATA_RELAY_OPEN_TO_ALL: &str = "data_relay_open_to_all";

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
    })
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
