//! Opening hours of the web console.
//!
//! The configuration (`[api] admin` and `web`) decides whether the web
//! console may exist at all. Where it may, it still stays closed until the
//! operator opens it for a while on the server itself, from the terminal
//! console or with `palveni-connect settings set --web-console 1h`. While it
//! is closed, `/admin` and the administration API answer 404, as if they
//! were switched off; at the end of the time it closes by itself.

use rusqlite::Connection;

use crate::error::{Error, Result};
use crate::store::{audit, settings};

/// The longest the web console stays open at a time.
pub const MAX_OPEN_SECS: u64 = 4 * 3600;

/// Opens the web console for `secs` seconds from `now` (replacing an
/// earlier opening) and returns when it closes. `actor_id` is `None` for
/// the terminal console and the command line, the only places that open it.
pub fn open(c: &Connection, actor_id: Option<&str>, secs: u64, now: u64) -> Result<u64> {
    if secs == 0 || secs > MAX_OPEN_SECS {
        return Err(Error::invalid(format!(
            "the web console opens for at most {} hours at a time",
            MAX_OPEN_SECS / 3600
        )));
    }
    let until = now + secs;
    settings::set_web_console_until(c, Some(until))?;
    audit(
        c,
        now,
        actor_id,
        "web_console.open",
        &format!("until {until} ({secs} s)"),
    )?;
    Ok(until)
}

/// Closes the web console now. Returns whether it was open.
pub fn close(c: &Connection, actor_id: Option<&str>, now: u64) -> Result<bool> {
    let was_open = settings::web_console_open(c, now)?;
    let was_set = settings::web_console_until(c)?.is_some();
    settings::set_web_console_until(c, None)?;
    if was_set {
        audit(
            c,
            now,
            actor_id,
            "web_console.close",
            if was_open { "closed early" } else { "" },
        )?;
    }
    Ok(was_open)
}

/// Records that an opening ran out (the console is already closed by then:
/// every request compares the time). Called periodically by the server and
/// by the terminal console; only one of them writes the record.
pub fn expire(c: &Connection, now: u64) -> Result<bool> {
    match settings::expire_web_console(c, now)? {
        Some(until) => {
            audit(c, now, None, "web_console.expire", &format!("at {until}"))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Store, recent_audit};

    #[test]
    fn the_web_console_opens_for_a_while_and_closes_by_itself() {
        let store = Store::open_in_memory().unwrap();
        store
            .call_blocking(|c| {
                let now = 1_800_000_000;
                assert!(!settings::web_console_open(c, now)?);
                assert!(open(c, None, 0, now).is_err());
                assert!(open(c, None, MAX_OPEN_SECS + 1, now).is_err());
                let until = open(c, None, 3600, now)?;
                assert_eq!(until, now + 3600);
                assert!(settings::web_console_open(c, now + 3599)?);
                assert_eq!(settings::load(c)?.web_console_until, Some(until));
                // Closed exactly at the end, before anyone records it.
                assert!(!settings::web_console_open(c, until)?);
                assert!(!expire(c, until - 1)?);
                assert!(expire(c, until)?);
                assert!(!expire(c, until + 10)?, "recorded once");
                assert_eq!(settings::load(c)?.web_console_until, None);
                // Closing early.
                open(c, None, 4 * 3600, now)?;
                assert!(close(c, None, now + 60)?);
                assert!(!settings::web_console_open(c, now + 61)?);
                assert!(!close(c, None, now + 62)?);
                let actions: Vec<String> = recent_audit(c, 10)?
                    .into_iter()
                    .map(|entry| entry.action)
                    .collect();
                assert_eq!(
                    actions,
                    [
                        "web_console.close",
                        "web_console.open",
                        "web_console.expire",
                        "web_console.open"
                    ]
                );
                Ok(())
            })
            .unwrap();
    }
}
