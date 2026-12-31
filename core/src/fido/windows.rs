//! Windows asks for the touch and the PIN itself.

use super::ctap::{confirmed, signed};
use super::{Get, Got, Made, Make, Reader, Stop};
use crate::error::{Error, Result, err, fail};
use airlink_desktop_winkey as key;
use zeroize::Zeroizing;

pub struct Windows;
impl From<key::Failure> for Error {
    fn from(f: key::Failure) -> Self {
        use key::Failure as F;
        match f {
            F::Missing => err("token_windows"),
            F::Cancelled => err("cancelled"),
            F::Other => err("token_other"),
            F::Known => err("token_known"),
            F::Old => err("token_old"),
            F::Code(c) => fail("token", format!("0x{c:08x}")),
        }
    }
}
impl Reader for Windows {
    fn make(&self, m: &Make, _: Option<&str>, _: &Stop) -> Result<Made> {
        // Said before a key is made that nothing can be done with
        if m.secret && key::version() < 4 {
            return Err(err("token_windows"));
        }
        let about = key::make(&key::Make {
            rp: &m.rp,
            name: &m.name,
            verify: m.verify,
            secret: m.secret,
            not: &m.not,
            random: crate::util::random(),
        })?;
        let s = signed(&about, &m.rp)?;
        confirmed(s.flags, m.verify)?;
        s.made.ok_or_else(|| err("token"))
    }
    fn get(&self, g: &Get, _: Option<&str>, _: &Stop) -> Result<Got> {
        let r =
            key::get(&key::Get { rp: &g.rp, ids: &g.ids, data: &g.data, verify: g.verify, salt: g.salt })?;
        let s = signed(&r.about, &g.rp)?;
        confirmed(s.flags, g.verify)?;
        Ok(Got {
            id: r.id,
            flags: s.flags,
            count: s.count,
            signature: r.signature,
            secret: r.secret.map(Zeroizing::new),
        })
    }
    fn own_window(&self) -> bool {
        true
    }
}
