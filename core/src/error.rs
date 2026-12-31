//! Every failure has a stable code that the interface translates, and a detail in the words of whatever failed.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct Error {
    pub code: String,
    pub detail: String,
    /// Values for the text, as the panel sent them.
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub params: serde_json::Value,
}
pub type Result<T, E = Error> = std::result::Result<T, E>;

pub fn err(code: &str) -> Error {
    fail(code, "")
}
pub fn fail(code: &str, detail: impl std::fmt::Display) -> Error {
    Error { code: code.into(), detail: detail.to_string(), params: serde_json::Value::Null }
}
impl Error {
    pub fn is(&self, code: &str) -> bool {
        self.code == code
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        let code = match e.kind() {
            K::NotFound => "file_not_found",
            K::PermissionDenied => "file_denied",
            K::AlreadyExists => "file_exists",
            K::StorageFull | K::QuotaExceeded => "disk_full",
            K::ConnectionRefused => "connection_refused",
            K::TimedOut => "timeout",
            K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::UnexpectedEof => "connection_lost",
            K::HostUnreachable | K::NetworkUnreachable => "unreachable",
            K::AddrInUse => "port_in_use",
            _ => "io",
        };
        fail(code, e)
    }
}
impl From<russh::Error> for Error {
    fn from(e: russh::Error) -> Self {
        match e {
            russh::Error::IO(e) => e.into(),
            russh::Error::Disconnect
            | russh::Error::HUP
            | russh::Error::SendError
            | russh::Error::RecvError => fail("connection_lost", e),
            russh::Error::UnknownKey => err("host_key_rejected"),
            russh::Error::KeepaliveTimeout | russh::Error::InactivityTimeout => fail("timeout", e),
            russh::Error::RequestDenied => fail("request_denied", e),
            e => fail("ssh", e),
        }
    }
}
impl From<russh::SendError> for Error {
    fn from(e: russh::SendError) -> Self {
        fail("connection_lost", e)
    }
}
impl From<russh_sftp::client::error::Error> for Error {
    fn from(e: russh_sftp::client::error::Error) -> Self {
        use russh_sftp::client::error::Error as S;
        use russh_sftp::protocol::StatusCode as C;
        match &e {
            S::Status(s) => {
                let code = match s.status_code {
                    C::NoSuchFile => "file_not_found",
                    C::PermissionDenied => "file_denied",
                    C::ConnectionLost | C::NoConnection => "connection_lost",
                    C::OpUnsupported => "unsupported",
                    _ => "sftp",
                };
                fail(code, &s.error_message)
            }
            S::Timeout => fail("timeout", e),
            S::UnexpectedBehavior(_) | S::IO(_) => fail("connection_lost", e),
            _ => fail("sftp", e),
        }
    }
}
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        let mut text = e.to_string();
        let mut s = std::error::Error::source(&e);
        while let Some(x) = s {
            text = x.to_string();
            s = x.source();
        }
        // The address can carry a path of a file, never a key: those travel in headers.
        let lower = text.to_lowercase();
        fail(
            if lower.contains("certificate") || lower.contains("unknownissuer") {
                "panel_certificate"
            } else if e.is_timeout() {
                "timeout"
            } else {
                "panel_unreachable"
            },
            text,
        )
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        fail("invalid_data", e)
    }
}
