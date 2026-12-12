//! `POST /register`: an invited person creates a login (iteration 2, P6.3; decision log D-073).
//! The bounds here are the server's rules, written into the schema; the server checks them in a
//! fixed order (the invite first) and answers one problem at a time.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A registration. Every field is required and no other field is accepted. Neither the invite
/// nor the password is ever logged, echoed or stored by the API: `Debug` prints neither.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisterRequest {
    /// The environment's invite secret, from the invite.
    pub invite: String,
    /// 3 to 20 ASCII letters, digits, `-` or `_`, starting with a letter; unique ignoring case;
    /// `you` and `unowned` are reserved. Surrounding whitespace is trimmed.
    #[schema(min_length = 3, max_length = 20)]
    pub username: String,
    /// The login's email address: printable ASCII, at most 254 bytes, one `@`. Surrounding
    /// whitespace is trimmed. dex lowercases it.
    #[schema(min_length = 3, max_length = 254)]
    pub email: String,
    /// At least 8 characters (Unicode scalar values), at most 72 bytes of UTF-8, and no control
    /// characters. Never trimmed or changed.
    #[schema(min_length = 8)]
    pub password: String,
}

impl std::fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RegisterRequest(..)")
    }
}

/// A login was created: log in through dex with the email address and password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisterAccepted {
    /// The username as stored (trimmed, case kept).
    pub username: String,
}
