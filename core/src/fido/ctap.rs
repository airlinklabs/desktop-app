//! The language of security keys: CTAP 2.0 and 2.1, as much of it as this app needs.
//! <https://fidoalliance.org/specs/fido-v2.1-ps-20210615/fido-client-to-authenticator-protocol-v2.1-ps-20210615.html>

use super::{Get, Got, Made, Make, Public, Reader, Stop, TOUCHED, VERIFIED};
use crate::error::{Error, Result, err, fail};
use crate::util::random;
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::NoPadding};
use ciborium::Value;
use hmac::{Hmac, KeyInit, Mac};
use p256::elliptic_curve::sec1::ToSec1Point;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// One security key that is there
pub trait Link: Send {
    /// Sends a command and waits for the answer, without understanding either.
    fn ask(&mut self, command: &[u8], stop: &Stop) -> Result<Vec<u8>>;
}
/// Where security keys come from
pub trait Plug: Send + Sync {
    /// Those that are there right now. May wait a moment for one.
    fn links(&self) -> Result<Vec<Box<dyn Link>>>;
    /// Nobody looks for one any more, and none was found.
    fn stop(&self) {}
    fn held(&self) -> bool {
        false
    }
}
pub struct Ctap<P>(pub P);

/// How long the person may look for it
const FIND: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_secs(2);
const MAKE: u8 = 1;
const GET: u8 = 2;
const INFO: u8 = 4;
const PIN: u8 = 6;
/// What a PIN is asked for, as bits
const MAY_MAKE: u8 = 1;
const MAY_GET: u8 = 2;

fn bad() -> Error {
    fail("token", "the answer could not be understood")
}
fn code(status: u8) -> Error {
    let code = match status {
        0x19 => "token_known",
        0x2D => "cancelled",
        0x2E => "token_other",
        0x27 | 0x2F | 0x30 | 0x3A => "token_untouched",
        0x31 => "token_pin_wrong",
        0x32 => "token_pin_blocked",
        0x34 => "token_pin_pause",
        0x35 => "token_no_pin",
        0x36 => "token_pin_needed",
        0x01 | 0x26 | 0x2B => "token_old",
        _ => "token",
    };
    fail(code, format!("0x{status:02x}"))
}

// ── CBOR ──────────────────────────────────────────────────────────────────────
fn bytes(b: &[u8]) -> Value {
    Value::Bytes(b.to_vec())
}
fn text(s: &str) -> Value {
    Value::Text(s.into())
}
/// Security keys want the names in order: numbers first, then short texts before long ones.
fn map<const N: usize>(v: [(i32, Value); N]) -> Value {
    Value::Map(v.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn names<const N: usize>(v: [(&str, Value); N]) -> Value {
    Value::Map(v.into_iter().map(|(k, v)| (text(k), v)).collect())
}
fn at(v: &Value, k: i32) -> Option<&Value> {
    let k = Value::from(k);
    v.as_map()?.iter().find(|(x, _)| *x == k).map(|(_, v)| v)
}
fn named<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.as_map()?.iter().find(|(x, _)| x.as_text() == Some(k)).map(|(_, v)| v)
}
fn array<const N: usize>(v: Option<&Value>) -> Option<[u8; N]> {
    v?.as_bytes()?.as_slice().try_into().ok()
}
fn call(l: &mut dyn Link, what: u8, v: Option<Value>, stop: &Stop) -> Result<Value> {
    let mut m = Zeroizing::new(vec![what]);
    if let Some(v) = v {
        ciborium::into_writer(&v, &mut *m).map_err(|e| fail("token", e))?;
    }
    let r = Zeroizing::new(l.ask(&m, stop)?);
    match r.split_first() {
        Some((0, [])) => Ok(Value::Null),
        Some((0, r)) => ciborium::from_reader(r).map_err(|_| bad()),
        Some((s, _)) => Err(code(*s)),
        None => Err(bad()),
    }
}

// ── What it can do ────────────────────────────────────────────────────────────
struct Info {
    /// Whether a PIN was set
    pin: bool,
    /// Whether a new key needs no PIN although there is one
    free: bool,
    /// Nothing works without the PIN.
    always: bool,
    /// Tokens for a PIN are bound to what they are for (2.1).
    bound: bool,
    secret: bool,
    protocol: u8,
}
fn info(l: &mut dyn Link, stop: &Stop) -> Result<Info> {
    let v = call(l, INFO, None, stop)?;
    let list = |k| at(&v, k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let has = |k, s: &str| list(k).iter().any(|x| x.as_text() == Some(s));
    if !list(1).iter().any(|x| x.as_text().is_some_and(|x| x.starts_with("FIDO_2_"))) {
        return Err(err("token_old"));
    }
    let on = |s| at(&v, 4).and_then(|o| named(o, s)).and_then(Value::as_bool).unwrap_or(false);
    let known = list(6).iter().filter_map(|x| x.as_integer()).find_map(|x| {
        let x = u8::try_from(x).ok()?;
        (x == 1 || x == 2).then_some(x)
    });
    Ok(Info {
        pin: on("clientPin"),
        free: on("makeCredUvNotRqd"),
        always: on("alwaysUv"),
        bound: on("pinUvAuthToken"),
        secret: has(2, "hmac-secret"),
        protocol: known.unwrap_or(1),
    })
}

// ── Secrets on the way ────────────────────────────────────────────────────────
/// Both sides agree on a key, so a PIN and secrets do not cross the cable or the air in the open.
struct Session {
    protocol: u8,
    /// Our half, for the other side
    ours: Value,
    mac: Zeroizing<[u8; 32]>,
    aes: Zeroizing<[u8; 32]>,
}
fn sign(protocol: u8, key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).map_err(|_| bad())?;
    m.update(data);
    let all = m.finalize().into_bytes();
    Ok(all[..if protocol == 1 { 16 } else { 32 }].into())
}
impl Session {
    fn new(l: &mut dyn Link, i: &Info, stop: &Stop) -> Result<Self> {
        let r = call(l, PIN, Some(map([(1, i.protocol.into()), (2, 2.into())])), stop)?;
        let theirs = at(&r, 1).ok_or_else(bad)?;
        let (x, y) = (array::<32>(at(theirs, -2)), array::<32>(at(theirs, -3)));
        let point = [&[4][..], &x.ok_or_else(bad)?, &y.ok_or_else(bad)?].concat();
        // Also checks that it lies on the curve
        let theirs = p256::PublicKey::from_sec1_bytes(&point).map_err(|_| bad())?;
        let own = loop {
            // All but a handful of the possible numbers are fine.
            let r = Zeroizing::new(random::<32>());
            if let Ok(k) = p256::SecretKey::from_slice(&r[..]) {
                break k;
            }
        };
        let half = own.public_key().to_sec1_point(false);
        let half = half.as_bytes();
        let ours = map([
            (1, 2.into()),
            (3, (-25).into()),
            (-1, 1.into()),
            (-2, bytes(&half[1..33])),
            (-3, bytes(&half[33..65])),
        ]);
        let z = p256::ecdh::diffie_hellman(own.to_nonzero_scalar(), theirs.as_affine());
        Self::with(i.protocol, ours, z.raw_secret_bytes())
    }
    fn with(protocol: u8, ours: Value, shared: &[u8]) -> Result<Self> {
        let (mut mac, mut aes) = (Zeroizing::new([0; 32]), Zeroizing::new([0; 32]));
        if protocol == 1 {
            mac.copy_from_slice(&Sha256::digest(shared));
            *aes = *mac;
        } else {
            let k = hkdf::Hkdf::<Sha256>::new(Some(&[0; 32]), shared);
            k.expand(b"CTAP2 HMAC key", &mut mac[..]).map_err(|_| bad())?;
            k.expand(b"CTAP2 AES key", &mut aes[..]).map_err(|_| bad())?;
        }
        Ok(Self { protocol, ours, mac, aes })
    }
    /// `data` fills whole blocks.
    fn close(&self, data: &[u8]) -> Result<Vec<u8>> {
        let iv = if self.protocol == 1 { [0; 16] } else { random::<16>() };
        let c = cbc::Encryptor::<aes::Aes256>::new((&*self.aes).into(), (&iv).into())
            .encrypt_padded_vec::<NoPadding>(data);
        Ok(if self.protocol == 1 { c } else { [&iv[..], &c].concat() })
    }
    fn open(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let (iv, data) = match self.protocol {
            1 => ([0; 16], data),
            _ => {
                let (iv, d) = data.split_at_checked(16).ok_or_else(bad)?;
                (iv.try_into().map_err(|_| bad())?, d)
            }
        };
        cbc::Decryptor::<aes::Aes256>::new((&*self.aes).into(), (&iv).into())
            .decrypt_padded_vec::<NoPadding>(data)
            .map(Zeroizing::new)
            .map_err(|_| bad())
    }
    /// Shows the PIN and gets a token that stands for it.
    fn pin(&self, l: &mut dyn Link, i: &Info, pin: &str, may: u8, rp: &str, stop: &Stop) -> Result<Token> {
        // Too short or too long for any. Asking would cost one of the few tries.
        if pin.chars().count() < 4 || pin.len() > 63 {
            return Err(self.wrong(l, stop));
        }
        let hash = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(pin.as_bytes())));
        let hash = bytes(&self.close(&hash[..16])?);
        let (p, k) = (self.protocol.into(), self.ours.clone());
        let ask = if i.bound {
            map([(1, p), (2, 9.into()), (3, k), (6, hash), (9, may.into()), (10, text(rp))])
        } else {
            map([(1, p), (2, 5.into()), (3, k), (6, hash)])
        };
        let r = match call(l, PIN, Some(ask), stop) {
            Err(e) if e.is("token_pin_wrong") => return Err(self.wrong(l, stop)),
            r => r?,
        };
        let t = at(&r, 2).and_then(Value::as_bytes).ok_or_else(bad)?;
        Ok(Token(self.protocol, self.open(t)?))
    }
    fn wrong(&self, l: &mut dyn Link, stop: &Stop) -> Error {
        let r = call(l, PIN, Some(map([(1, self.protocol.into()), (2, 1.into())])), stop);
        let left = r.ok().and_then(|r| at(&r, 3)?.as_integer()).and_then(|n| u8::try_from(n).ok());
        Error { params: json!({ "left": left }), ..err("token_pin_wrong") }
    }
}
struct Token(u8, Zeroizing<Vec<u8>>);
impl Token {
    /// The entries that prove the PIN for this request
    fn prove(&self, hash: &[u8]) -> Result<(Value, Value)> {
        Ok((bytes(&sign(self.0, &self.1, hash)?), self.0.into()))
    }
}

// ── Answers ───────────────────────────────────────────────────────────────────
/// What a security key signs besides the data: for whom, what the person did, a counter, and a new key
pub(super) struct Signed {
    pub flags: u8,
    pub count: u32,
    pub made: Option<Made>,
    extensions: Option<Value>,
}
pub(super) fn signed(b: &[u8], rp: &str) -> Result<Signed> {
    let (head, mut rest) = b.split_at_checked(37).ok_or_else(bad)?;
    if head[..32] != Sha256::digest(rp.as_bytes())[..] {
        return Err(bad());
    }
    let flags = head[32];
    let count = u32::from_be_bytes([head[33], head[34], head[35], head[36]]);
    let mut made = None;
    if flags & 0x40 != 0 {
        let (head, r) = rest.split_at_checked(18).ok_or_else(bad)?;
        let n = usize::from(u16::from_be_bytes([head[16], head[17]]));
        let (id, r) = r.split_at_checked(n).ok_or_else(bad)?;
        rest = r;
        let key: Value = ciborium::from_reader(&mut rest).map_err(|_| bad())?;
        made = Some(Made { id: id.into(), public: public(&key).ok_or_else(|| err("token_old"))? });
    }
    let extensions = match flags & 0x80 {
        0 => None,
        _ => Some(ciborium::from_reader(&mut rest).map_err(|_| bad())?),
    };
    Ok(Signed { flags, count, made, extensions })
}
fn public(k: &Value) -> Option<Public> {
    let x = array::<32>(at(k, -2))?;
    match i64::try_from(at(k, 3)?.as_integer()?).ok()? {
        -8 => Some(Public::Ed25519(x)),
        -7 => {
            let p = [&[4][..], &x, &array::<32>(at(k, -3))?].concat();
            p.try_into().ok().map(Public::P256)
        }
        _ => None,
    }
}
/// Whether the person did what was asked for. The security key says so, and signs it.
pub(super) fn confirmed(flags: u8, verify: bool) -> Result<()> {
    let need = TOUCHED | if verify { VERIFIED } else { 0 };
    if flags & need == need { Ok(()) } else { Err(fail("token", "not confirmed")) }
}
fn list(ids: &[Vec<u8>]) -> Value {
    ids.iter().map(|i| names([("id", bytes(i)), ("type", text("public-key"))])).collect::<Vec<_>>().into()
}
fn push(m: &mut Value, k: i32, v: Value) {
    if let Value::Map(m) = m {
        m.push((k.into(), v));
    }
}

impl<P: Plug> Ctap<P> {
    fn wait(&self, stop: &Stop) -> Result<Vec<Box<dyn Link>>> {
        let start = Instant::now();
        let mut failed: Option<Instant> = None;
        let e = loop {
            if stop.is_set() {
                break err("cancelled");
            }
            match self.0.links() {
                Ok(l) if !l.is_empty() => return Ok(l),
                Ok(_) if start.elapsed() > FIND => break err("token_missing"),
                Ok(_) => std::thread::sleep(Duration::from_millis(250)),
                // Right after it is plugged in, the system may not have given out the rights yet.
                Err(e) if failed.get_or_insert_with(Instant::now).elapsed() > SETTLE => break e,
                Err(_) => std::thread::sleep(Duration::from_millis(250)),
            }
        };
        self.0.stop();
        Err(e)
    }
    /// Asks without a touch whether it holds one of these keys.
    fn holds(l: &mut dyn Link, g: &Get, stop: &Stop) -> bool {
        let ask = map([
            (1, text(&g.rp)),
            (2, bytes(&[0; 32])),
            (3, list(&g.ids)),
            (5, names([("up", false.into())])),
        ]);
        call(l, GET, Some(ask), stop).is_ok()
    }
}
impl<P: Plug> Reader for Ctap<P> {
    fn held(&self) -> bool {
        self.0.held()
    }
    fn make(&self, m: &Make, pin: Option<&str>, stop: &Stop) -> Result<Made> {
        let mut all = self.wait(stop)?;
        let [l] = &mut all[..] else { return Err(err("token_several")) };
        let l = &mut **l;
        let i = info(l, stop)?;
        if m.secret && !i.secret {
            return Err(err("token_old"));
        }
        if (m.verify || i.always) && !i.pin {
            return Err(err("token_no_pin"));
        }
        let hash = random::<32>();
        let kind = |a: i32| names([("alg", a.into()), ("type", text("public-key"))]);
        let mut ask = map([
            (1, bytes(&hash)),
            (2, names([("id", text(&m.rp)), ("name", text("Airlink"))])),
            (
                3,
                names([
                    ("id", bytes(&random::<32>())),
                    ("name", text(&m.name)),
                    ("displayName", text(&m.name)),
                ]),
            ),
            (4, vec![kind(-8), kind(-7)].into()),
        ]);
        if !m.not.is_empty() {
            push(&mut ask, 5, list(&m.not));
        }
        if m.secret {
            push(&mut ask, 6, names([("hmac-secret", true.into())]));
        }
        if i.pin && (m.verify || i.always || !i.free) {
            let pin = pin.ok_or_else(|| err("token_pin_needed"))?;
            let t = Session::new(l, &i, stop)?.pin(l, &i, pin, MAY_MAKE, &m.rp, stop)?;
            let (proof, protocol) = t.prove(&hash)?;
            push(&mut ask, 8, proof);
            push(&mut ask, 9, protocol);
        }
        let r = call(l, MAKE, Some(ask), stop)?;
        let s = signed(at(&r, 2).and_then(Value::as_bytes).ok_or_else(bad)?, &m.rp)?;
        confirmed(s.flags, m.verify)?;
        if m.secret
            && s.extensions.as_ref().and_then(|e| named(e, "hmac-secret")).and_then(Value::as_bool)
                != Some(true)
        {
            return Err(err("token_old"));
        }
        s.made.ok_or_else(bad)
    }
    fn get(&self, g: &Get, pin: Option<&str>, stop: &Stop) -> Result<Got> {
        let mut all = self.wait(stop)?;
        // With several plugged in, the right one is found without a touch. Some only admit to a key after the PIN.
        let n = match all.iter_mut().position(|l| Self::holds(&mut **l, g, stop)) {
            Some(n) => n,
            None if g.verify && all.len() == 1 => 0,
            None => return Err(err(if stop.is_set() { "cancelled" } else { "token_other" })),
        };
        let l = &mut *all[n];
        let i = info(l, stop)?;
        let verify = g.verify || i.always;
        if verify && !i.pin {
            return Err(err("token_no_pin"));
        }
        if g.salt.is_some() && !i.secret {
            return Err(err("token_old"));
        }
        if verify && pin.is_none() {
            return Err(err("token_pin_needed"));
        }
        let hash: [u8; 32] = Sha256::digest(&g.data).into();
        let mut ask = map([(1, text(&g.rp)), (2, bytes(&hash)), (3, list(&g.ids))]);
        let s = if verify || g.salt.is_some() { Some(Session::new(l, &i, stop)?) } else { None };
        if let (Some(s), Some(salt)) = (&s, &g.salt) {
            let salt = s.close(salt)?;
            let proof = sign(s.protocol, &s.mac[..], &salt)?;
            let mut v = map([(1, s.ours.clone()), (2, bytes(&salt)), (3, bytes(&proof))]);
            if s.protocol != 1 {
                push(&mut v, 4, s.protocol.into());
            }
            push(&mut ask, 4, names([("hmac-secret", v)]));
        }
        if let (true, Some(s), Some(pin)) = (verify, &s, pin) {
            let (proof, protocol) = s.pin(l, &i, pin, MAY_GET, &g.rp, stop)?.prove(&hash)?;
            push(&mut ask, 6, proof);
            push(&mut ask, 7, protocol);
        }
        let r = call(l, GET, Some(ask), stop)?;
        let a = signed(at(&r, 2).and_then(Value::as_bytes).ok_or_else(bad)?, &g.rp)?;
        confirmed(a.flags, g.verify)?;
        // With only one to choose from it may leave out which one it was.
        let id = at(&r, 1).and_then(|c| named(c, "id")).and_then(Value::as_bytes);
        let id = id.or_else(|| g.ids.first().filter(|_| g.ids.len() == 1)).ok_or_else(bad)?.clone();
        let secret = match (&s, &g.salt) {
            (Some(s), Some(_)) => {
                let e = a.extensions.as_ref().and_then(|e| named(e, "hmac-secret"));
                let v = s.open(e.and_then(Value::as_bytes).ok_or_else(|| err("token_old"))?)?;
                Some(Zeroizing::new(v[..].try_into().map_err(|_| bad())?))
            }
            _ => None,
        };
        let signature = at(&r, 3).and_then(Value::as_bytes).ok_or_else(bad)?.clone();
        Ok(Got { id, flags: a.flags, count: a.count, signature, secret })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Protocol 1 with the values that the library of Yubico is tested with. The security key in `core/tests` pads
    /// here, which the standard does not.
    #[test]
    fn protocol_1() {
        let hex = |s| hex::decode(s).unwrap();
        let own = p256::SecretKey::from_slice(&hex(
            "7452e599fee739d8a653f6a507343d12d382249108a651402520b72f24fe7684",
        ));
        let theirs = p256::PublicKey::from_sec1_bytes(&hex(concat!(
            "040501d5bc78da9252560a26cb08fcc60cbe0b6d3b8e1d1fcee514fac0af675168",
            "d551b3ed46f665731f95b4532939c25d91db7eb844bd96d4abd4083785f8df47"
        )));
        let z = p256::ecdh::diffie_hellman(own.unwrap().to_nonzero_scalar(), theirs.unwrap().as_affine());
        let s = Session::with(1, Value::Null, z.raw_secret_bytes()).unwrap();
        assert_eq!(s.aes[..], hex("c42a039d548100dfba521e487debcbbb8b66bb7496f8b1862a7a395ed83e1a1c"));
        let pin = Sha256::digest(b"1234");
        assert_eq!(s.close(&pin[..16]).unwrap(), hex("afe8327ce416da8ee3d057589c2ce1a9"));
        let token = s.open(&hex("7a9f98e31b77be90f9c64d12e9635040")).unwrap();
        assert_eq!(token[..], hex("aff12c6dcfbf9df52f7a09211e8865cd"));
        assert_eq!(sign(1, &token, b"x").unwrap().len(), 16);
    }
    /// Whatever a broken or hostile one sends is an error and nothing worse.
    #[test]
    fn hostile_answers() {
        let mut b = Sha256::digest(b"x").to_vec();
        b.extend([0xc5, 0, 0, 0, 1]);
        for n in 0..b.len() {
            assert!(signed(&b[..n], "x").is_err());
        }
        b.extend([[0; 16].as_slice(), &[0xff, 0xff], &[1; 40]].concat());
        assert!(signed(&b, "x").is_err() && signed(&b, "y").is_err());
        assert!(confirmed(VERIFIED, true).is_err() && confirmed(TOUCHED, true).is_err());
    }
}
