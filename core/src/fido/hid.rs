//! Commands for a security key in packets of 64 bytes, as they go over USB.

use super::Stop;
use super::ctap::Link;
use crate::error::{Error, Result, err, fail};
use crate::util::random;
use std::time::{Duration, Instant};

pub type Packet = [u8; 64];
pub trait Wire: Send {
    fn write(&mut self, p: &Packet) -> Result<()>;
    /// Nothing after this time is no error.
    fn read(&mut self, wait: Duration) -> Result<Option<Packet>>;
}
const ALL: [u8; 4] = [0xff; 4];
const INIT: u8 = 0x86;
const CBOR: u8 = 0x90;
const CANCEL: u8 = 0x91;
const ALIVE: u8 = 0xbb;
const FAILED: u8 = 0xbf;
/// What fits into one packet and 128 more
const LONGEST: usize = 57 + 128 * 59;
/// While it waits for a touch, it says so ten times a second.
const SILENT: Duration = Duration::from_secs(5);

fn bad() -> Error {
    fail("token", "the security key does not answer as expected")
}
pub struct Hid<W> {
    wire: W,
    channel: [u8; 4],
}
impl<W: Wire> Hid<W> {
    pub fn new(wire: W) -> Result<Self> {
        let mut h = Self { wire, channel: ALL };
        let nonce = random::<8>();
        h.send(INIT, &nonce)?;
        let start = Instant::now();
        // Other programs talk to it too, and their answers arrive here as well.
        while start.elapsed() < SILENT {
            let r = h.receive(INIT, &Stop::default())?;
            if r.len() >= 17 && r[..8] == nonce {
                h.channel = [r[8], r[9], r[10], r[11]];
                return if r[16] & 4 != 0 { Ok(h) } else { Err(err("token_old")) };
            }
        }
        Err(bad())
    }
    fn send(&mut self, command: u8, data: &[u8]) -> Result<()> {
        if data.len() > LONGEST {
            return Err(err("too_large"));
        }
        let (first, rest) = data.split_at(data.len().min(57));
        let mut p = [0; 64];
        p[..4].copy_from_slice(&self.channel);
        p[4] = command;
        p[5..7].copy_from_slice(&(data.len() as u16).to_be_bytes());
        p[7..7 + first.len()].copy_from_slice(first);
        self.wire.write(&p)?;
        for (n, part) in rest.chunks(59).enumerate() {
            let mut p = [0; 64];
            p[..4].copy_from_slice(&self.channel);
            p[4] = n as u8;
            p[5..5 + part.len()].copy_from_slice(part);
            self.wire.write(&p)?;
        }
        Ok(())
    }
    /// The next packet on this channel
    fn next(&mut self, stop: &Stop, told: &mut bool) -> Result<Packet> {
        let start = Instant::now();
        while start.elapsed() < SILENT {
            if stop.is_set() && !*told {
                *told = true;
                self.send(CANCEL, &[])?;
            }
            if let Some(p) = self.wire.read(Duration::from_millis(200))?
                && p[..4] == self.channel
            {
                return Ok(p);
            }
        }
        Err(bad())
    }
    fn receive(&mut self, command: u8, stop: &Stop) -> Result<Vec<u8>> {
        let mut told = false;
        let p = loop {
            let p = self.next(stop, &mut told)?;
            match p[4] {
                ALIVE => {}
                FAILED => return Err(fail("token", format!("0x{:02x}", p[7]))),
                c if c == command => break p,
                _ => {}
            }
        };
        let n = usize::from(u16::from_be_bytes([p[5], p[6]]));
        if n > LONGEST {
            return Err(bad());
        }
        let mut all = p[7..].to_vec();
        let mut part = 0;
        while all.len() < n {
            let p = self.next(stop, &mut told)?;
            if p[4] != part {
                return Err(bad());
            }
            part += 1;
            all.extend(&p[5..]);
        }
        all.truncate(n);
        Ok(all)
    }
}
impl<W: Wire> Link for Hid<W> {
    fn ask(&mut self, command: &[u8], stop: &Stop) -> Result<Vec<u8>> {
        self.send(CBOR, command)?;
        self.receive(CBOR, stop)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct Usb;
#[cfg(any(target_os = "linux", target_os = "macos"))]
impl super::ctap::Plug for Usb {
    fn links(&self) -> Result<Vec<Box<dyn Link>>> {
        let lost = |e: hidapi::HidError| fail("token", e);
        let api = hidapi::HidApi::new().map_err(lost)?;
        let (mut all, mut failed): (Vec<Box<dyn Link>>, _) = (vec![], None);
        for d in api.device_list().filter(|d| d.usage_page() == 0xf1d0 && d.usage() == 1) {
            let open = d.open_device(&api).map_err(|e| {
                // Without the rules that come with systemd only root may talk to it.
                let denied = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(std::path::Path::new(&*d.path().to_string_lossy()));
                let denied = denied.is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
                fail(if denied { "token_access" } else { "token" }, e)
            });
            match open.and_then(Hid::new) {
                Ok(h) => all.push(Box::new(h)),
                Err(e) => failed = Some(e),
            }
        }
        match failed {
            Some(e) if all.is_empty() => Err(e),
            _ => Ok(all),
        }
    }
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Wire for hidapi::HidDevice {
    fn write(&mut self, p: &Packet) -> Result<()> {
        // The first byte is the number of the report, and there is only one.
        let all = [&[0][..], p].concat();
        hidapi::HidDevice::write(self, &all).map(|_| ()).map_err(|e| fail("token", e))
    }
    fn read(&mut self, wait: Duration) -> Result<Option<Packet>> {
        let mut p = [0; 64];
        let n = self.read_timeout(&mut p, wait.as_millis() as i32).map_err(|e| fail("token", e))?;
        Ok((n > 0).then_some(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    /// Answers with what it was asked, in the same packets, and says before that it waits.
    #[derive(Default)]
    struct Echo {
        out: VecDeque<Packet>,
        left: usize,
        cancelled: bool,
    }
    impl Wire for Echo {
        fn write(&mut self, p: &Packet) -> Result<()> {
            let mut other = [7; 64];
            other[4] = CBOR;
            if p[4] == INIT {
                let mut r = *p;
                r[6] = 17;
                r[15..19].copy_from_slice(&[1, 2, 3, 4]);
                r[23] = 4;
                let mut foreign = r;
                foreign[7] ^= 1;
                self.out.extend([foreign, r]);
                return Ok(());
            }
            assert_eq!(p[..4], [1, 2, 3, 4]);
            if p[4] == CANCEL {
                self.cancelled = true;
                return Ok(());
            }
            if p[4] == CBOR {
                let mut alive = *p;
                alive[4] = ALIVE;
                self.out.extend([alive, other]);
                self.left = usize::from(u16::from_be_bytes([p[5], p[6]]));
            }
            self.out.push_back(*p);
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Packet>> {
            Ok(self.out.pop_front())
        }
    }
    #[test]
    fn packets() {
        let mut h = Hid::new(Echo::default()).unwrap();
        for n in [0, 1, 56, 57, 58, 116, 117, 1000, LONGEST] {
            let data: Vec<u8> = (0..n).map(|i| i as u8).collect();
            assert!(h.ask(&data, &Stop::default()).unwrap() == data, "{n}");
        }
        assert!(h.ask(&vec![0; LONGEST + 1], &Stop::default()).is_err());
        assert!(!h.wire.cancelled);
        let stop = Stop::default();
        stop.set();
        h.ask(&[1], &stop).unwrap();
        assert!(h.wire.cancelled);
    }
}
