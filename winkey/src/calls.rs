use crate::{Failure, Get, Got, Make};
use std::ffi::c_void;
use std::sync::OnceLock;
use windows::Win32::Foundation::HWND;
use windows::Win32::Networking::WindowsWebServices::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{BOOL, HRESULT, PCSTR, PCWSTR, s, w};

/// How long the window stays open
const WAIT: u32 = 60_000;

type Version = unsafe extern "system" fn() -> u32;
type MakeCall = unsafe extern "system" fn(
    HWND,
    *const WEBAUTHN_RP_ENTITY_INFORMATION,
    *const WEBAUTHN_USER_ENTITY_INFORMATION,
    *const WEBAUTHN_COSE_CREDENTIAL_PARAMETERS,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    *mut *mut WEBAUTHN_CREDENTIAL_ATTESTATION,
) -> HRESULT;
type GetCall = unsafe extern "system" fn(
    HWND,
    PCWSTR,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
    *mut *mut WEBAUTHN_ASSERTION,
) -> HRESULT;
type FreeMade = unsafe extern "system" fn(*const WEBAUTHN_CREDENTIAL_ATTESTATION);
type FreeGot = unsafe extern "system" fn(*const WEBAUTHN_ASSERTION);
struct Calls {
    version: u32,
    make: MakeCall,
    get: GetCall,
    free_made: FreeMade,
    free_got: FreeGot,
}
/// Looked up while running. Bound to the library directly, the app would not even start on a Windows without it.
fn calls() -> Option<&'static Calls> {
    static CALLS: OnceLock<Option<Calls>> = OnceLock::new();
    CALLS
        .get_or_init(|| {
            // SAFETY: the name is a constant, and only the folder of the system is searched. The library stays loaded.
            let lib =
                unsafe { LoadLibraryExW(w!("webauthn.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
            // SAFETY: `lib` is loaded and the names are constants that end with a zero.
            let find = |name: PCSTR| unsafe { GetProcAddress(lib, name) };
            // SAFETY: the types are those of webauthn.h for these names, and all pointers to functions have one size.
            unsafe {
                let version: Version = std::mem::transmute(find(s!("WebAuthNGetApiVersionNumber"))?);
                let make: MakeCall = std::mem::transmute(find(s!("WebAuthNAuthenticatorMakeCredential"))?);
                let get: GetCall = std::mem::transmute(find(s!("WebAuthNAuthenticatorGetAssertion"))?);
                let free_made: FreeMade = std::mem::transmute(find(s!("WebAuthNFreeCredentialAttestation"))?);
                let free_got: FreeGot = std::mem::transmute(find(s!("WebAuthNFreeAssertion"))?);
                Some(Calls { version: version(), make, get, free_made, free_got })
            }
        })
        .as_ref()
}
/// Secrets for the vault need version 4.
pub fn version() -> u32 {
    calls().map_or(0, |c| c.version)
}

fn wide(s: &str) -> Vec<u16> {
    // A zero inside would end it early.
    s.chars().filter(|c| *c != '\0').collect::<String>().encode_utf16().chain([0]).collect()
}
/// Copies memory of the system.
///
/// # Safety
/// `p` is null or points to `n` bytes that can be read.
unsafe fn copy(p: *const u8, n: u32) -> Vec<u8> {
    if p.is_null() || n == 0 {
        return vec![];
    }
    // SAFETY: promised by the caller
    unsafe { std::slice::from_raw_parts(p, n as usize) }.to_vec()
}
fn failure(r: HRESULT) -> Failure {
    match r.0 as u32 {
        // ERROR_CANCELLED, NTE_USER_CANCELLED, ERROR_TIMEOUT
        0x8007_04C7 | 0x8009_0036 | 0x8007_05B4 => Failure::Cancelled,
        // NTE_NOT_FOUND, NTE_DEVICE_NOT_FOUND
        0x8009_0011 | 0x8009_0035 => Failure::Other,
        // NTE_EXISTS
        0x8009_000F => Failure::Known,
        // NTE_NOT_SUPPORTED, ERROR_NOT_SUPPORTED
        0x8009_0029 | 0x8007_0032 => Failure::Old,
        _ => Failure::Code(r.0),
    }
}
/// The system does not write into what it gets, although the types say that it may.
fn client(data: &[u8]) -> WEBAUTHN_CLIENT_DATA {
    WEBAUTHN_CLIENT_DATA {
        dwVersion: WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
        cbClientDataJSON: data.len() as u32,
        pbClientDataJSON: data.as_ptr().cast_mut(),
        pwszHashAlgId: WEBAUTHN_HASH_ALGORITHM_SHA_256,
    }
}
/// A list of keys, and the memory that it points to
struct List {
    _all: Vec<WEBAUTHN_CREDENTIAL_EX>,
    _each: Vec<*mut WEBAUTHN_CREDENTIAL_EX>,
    list: WEBAUTHN_CREDENTIAL_LIST,
}
fn list(ids: &[Vec<u8>]) -> List {
    let mut all: Vec<_> = ids
        .iter()
        .map(|i| WEBAUTHN_CREDENTIAL_EX {
            dwVersion: WEBAUTHN_CREDENTIAL_EX_CURRENT_VERSION,
            cbId: i.len() as u32,
            pbId: i.as_ptr().cast_mut(),
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
            dwTransports: 0,
        })
        .collect();
    let mut each: Vec<_> = all.iter_mut().map(|c| c as *mut _).collect();
    let list = WEBAUTHN_CREDENTIAL_LIST { cCredentials: each.len() as u32, ppCredentials: each.as_mut_ptr() };
    // Moving a `Vec` does not move what is in it.
    List { _all: all, _each: each, list }
}
fn need(verify: bool) -> u32 {
    if verify {
        WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED
    } else {
        WEBAUTHN_USER_VERIFICATION_REQUIREMENT_DISCOURAGED
    }
}

/// Returns what the security key says about the new key.
pub fn make(m: &Make) -> Result<Vec<u8>, Failure> {
    let c = calls().ok_or(Failure::Missing)?;
    let (rp, name) = (wide(m.rp), wide(m.name));
    let about = WEBAUTHN_RP_ENTITY_INFORMATION {
        dwVersion: WEBAUTHN_RP_ENTITY_INFORMATION_CURRENT_VERSION,
        pwszId: PCWSTR(rp.as_ptr()),
        pwszName: w!("Airlink"),
        pwszIcon: PCWSTR::null(),
    };
    let user = WEBAUTHN_USER_ENTITY_INFORMATION {
        dwVersion: WEBAUTHN_USER_ENTITY_INFORMATION_CURRENT_VERSION,
        cbId: m.random.len() as u32,
        pbId: m.random.as_ptr().cast_mut(),
        pwszName: PCWSTR(name.as_ptr()),
        pwszIcon: PCWSTR::null(),
        pwszDisplayName: PCWSTR(name.as_ptr()),
    };
    // Ed25519 first, and P-256 for older ones
    let mut kinds =
        [-8, WEBAUTHN_COSE_ALGORITHM_ECDSA_P256_WITH_SHA256].map(|a| WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
            dwVersion: WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION,
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
            lAlg: a,
        });
    let kinds = WEBAUTHN_COSE_CREDENTIAL_PARAMETERS {
        cCredentialParameters: kinds.len() as u32,
        pCredentialParameters: kinds.as_mut_ptr(),
    };
    let mut yes = BOOL::from(true);
    let mut extension = WEBAUTHN_EXTENSION {
        pwszExtensionIdentifier: WEBAUTHN_EXTENSIONS_IDENTIFIER_HMAC_SECRET,
        cbExtension: size_of::<BOOL>() as u32,
        pvExtension: (&raw mut yes).cast::<c_void>(),
    };
    let mut not = list(m.not);
    let mut o = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
        dwVersion: WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_3,
        dwTimeoutMilliseconds: WAIT,
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
        dwUserVerificationRequirement: need(m.verify),
        dwAttestationConveyancePreference: WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
        ..Default::default()
    };
    if !m.not.is_empty() {
        o.pExcludeCredentialList = &raw mut not.list;
    }
    if m.secret {
        o.Extensions = WEBAUTHN_EXTENSIONS { cExtensions: 1, pExtensions: &raw mut extension };
        // Windows ignores the wish for secrets unless the key is also kept inside of the security key.
        o.bRequireResidentKey = yes;
    }
    let data = client(&m.random);
    let mut out = std::ptr::null_mut();
    // SAFETY: everything the structures point to lives until the end of this function, and the versions in them say how
    // much of them is filled.
    let r = unsafe { (c.make)(GetForegroundWindow(), &about, &user, &kinds, &data, &o, &mut out) };
    if r.is_err() {
        return Err(failure(r));
    }
    if out.is_null() {
        return Err(Failure::Code(0));
    }
    // SAFETY: the call succeeded, so `out` is valid until it is freed, which happens once and after copying.
    unsafe {
        let about = copy((*out).pbAuthenticatorData, (*out).cbAuthenticatorData);
        (c.free_made)(out);
        Ok(about)
    }
}

pub fn get(g: &Get) -> Result<Got, Failure> {
    let c = calls().ok_or(Failure::Missing)?;
    if g.salt.is_some() && c.version < WEBAUTHN_API_VERSION_4 {
        return Err(Failure::Missing);
    }
    let rp = wide(g.rp);
    let mut ids = list(g.ids);
    let mut o = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_4,
        dwTimeoutMilliseconds: WAIT,
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
        dwUserVerificationRequirement: need(g.verify),
        pAllowCredentialList: &raw mut ids.list,
        ..Default::default()
    };
    let mut salt = g.salt.unwrap_or_default();
    let mut one = WEBAUTHN_HMAC_SECRET_SALT {
        cbFirst: salt.len() as u32,
        pbFirst: salt.as_mut_ptr(),
        ..Default::default()
    };
    let mut salts = WEBAUTHN_HMAC_SECRET_SALT_VALUES { pGlobalHmacSalt: &raw mut one, ..Default::default() };
    if g.salt.is_some() {
        o.dwVersion = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_6;
        // The value as it is, not as browsers change it
        o.dwFlags = WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG;
        o.pHmacSecretSaltValues = &raw mut salts;
    }
    let data = client(g.data);
    let mut out = std::ptr::null_mut();
    // SAFETY: as above
    let r = unsafe { (c.get)(GetForegroundWindow(), PCWSTR(rp.as_ptr()), &data, &o, &mut out) };
    if r.is_err() {
        return Err(failure(r));
    }
    if out.is_null() {
        return Err(Failure::Code(0));
    }
    // SAFETY: the call succeeded, so `out` is valid until it is freed, which happens once and after copying. The secret is
    // only there from version 3 of the structure on.
    unsafe {
        let a = &*out;
        let secret = if g.salt.is_some() && a.dwVersion >= 3 && !a.pHmacSecret.is_null() {
            copy((*a.pHmacSecret).pbFirst, (*a.pHmacSecret).cbFirst).try_into().ok()
        } else {
            None
        };
        let got = Got {
            id: copy(a.Credential.pbId, a.Credential.cbId),
            about: copy(a.pbAuthenticatorData, a.cbAuthenticatorData),
            signature: copy(a.pbSignature, a.cbSignature),
            secret,
        };
        (c.free_got)(out);
        Ok(got)
    }
}
