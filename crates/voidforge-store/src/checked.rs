//! A sqlx error as a log line may show it (P7.4, D-079; the telemetry evaluation's L-4 and D4).
//!
//! sqlx's own `Display` adds Postgres's C source line (` at line 1014`) and a prefix, and the
//! `Debug` carries DETAIL, which can quote a row's values (`Key (username)=(…) already exists`).
//! [`Checked`] keeps the cause and nothing else:
//! - an error the server returned: its message and SQLSTATE only, never DETAIL, HINT, WHERE or a
//!   constraint's values;
//! - an io error (a refused connect, a DNS failure): the OS's text, which names no address;
//! - TLS: the TLS error;
//! - the connect options: fixed text, since sqlx's may quote them;
//! - anything else: sqlx's text, which holds no URL.
//!
//! The message itself can quote a value for a few SQLSTATEs: 22P02 says `invalid input syntax for
//! type uuid: "…"`, quoting the text it was given. No path reaches one today, since every bind is
//! typed on the Rust side; a future bind of user text into a typed column would need its own
//! check (R1's N2).

use std::fmt;

/// `Display` for a sqlx error, checked to carry no row data, URL or source line.
#[derive(Debug, Clone, Copy)]
pub struct Checked<'a>(pub &'a sqlx::Error);

impl fmt::Display for Checked<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            sqlx::Error::Database(db) => {
                f.write_str(db.message())?;
                if let Some(code) = db.code() {
                    write!(f, " (SQLSTATE {code})")?;
                }
                Ok(())
            }
            sqlx::Error::Io(e) => write!(f, "{e}"),
            sqlx::Error::Tls(e) => write!(f, "TLS failed: {e}"),
            sqlx::Error::Configuration(_) => f.write_str("the database settings were refused"),
            other => write!(f, "{other}"),
        }
    }
}

/// The SQLSTATE of an error the server returned, if it is one.
#[must_use]
pub fn sqlstate(error: &sqlx::Error) -> Option<String> {
    match error {
        sqlx::Error::Database(db) => db.code().map(std::borrow::Cow::into_owned),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_and_settings_name_no_address() {
        let refused = sqlx::Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionRefused));
        assert_eq!(Checked(&refused).to_string(), "connection refused");
        let settings = sqlx::Error::Configuration("postgres://u:secret@h/db".into());
        assert_eq!(
            Checked(&settings).to_string(),
            "the database settings were refused"
        );
        assert_eq!(
            Checked(&sqlx::Error::PoolTimedOut).to_string(),
            sqlx::Error::PoolTimedOut.to_string()
        );
    }
}
