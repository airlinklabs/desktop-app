//! Security keys on Windows. The system shows its own windows for the touch and the PIN.
#![cfg(windows)]

mod calls;
pub use calls::{get, make, version};

/// See the types with the same names in `core/src/fido`.
pub struct Make<'a> {
    pub rp: &'a str,
    pub name: &'a str,
    pub verify: bool,
    pub secret: bool,
    pub not: &'a [Vec<u8>],
    pub random: [u8; 32],
}
pub struct Get<'a> {
    pub rp: &'a str,
    pub ids: &'a [Vec<u8>],
    pub data: &'a [u8],
    pub verify: bool,
    pub salt: Option<[u8; 32]>,
}
pub struct Got {
    pub id: Vec<u8>,
    /// What was signed besides the data
    pub about: Vec<u8>,
    pub signature: Vec<u8>,
    pub secret: Option<[u8; 32]>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Failure {
    /// This Windows has no such function.
    Missing,
    /// The person closed the window, or did nothing.
    Cancelled,
    /// The security key is not the right one.
    Other,
    /// It holds one of [`Make::not`].
    Known,
    /// It cannot do what was asked for.
    Old,
    Code(i32),
}
