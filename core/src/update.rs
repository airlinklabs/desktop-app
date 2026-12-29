//! Updates on phones. Computers use the updater of Tauri with the same list and the same key; Android has none, so
//! here the file is found, checked and saved, and the system asks whether to install it.

use crate::error::{Error, Result, err, fail};
use crate::panel::web;
use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

/// Far above the size of the app
const MOST: usize = 300 << 20;

pub struct Found {
    pub version: String,
    pub notes: String,
    url: String,
    signature: String,
}
fn odd(e: impl std::fmt::Display) -> Error {
    fail("update_invalid", e)
}
fn client() -> Result<reqwest::Client> {
    Ok(web()?.https_only(!cfg!(test)).read_timeout(Duration::from_secs(60)).build()?)
}
/// The newer version in `list`, if there is one for this system.
pub async fn find(list: &str, system: &str, own: &str) -> Result<Option<Found>> {
    let r = client()?.get(list).send().await?;
    if !r.status().is_success() {
        return Err(fail("update_missing", r.status()));
    }
    let v: Value = r.json().await?;
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let version = text(&v["version"]).ok_or_else(|| err("update_invalid"))?;
    if Version::parse(&version).map_err(odd)? <= Version::parse(own).map_err(odd)? {
        return Ok(None);
    }
    let file = &v["platforms"][system];
    let (Some(url), Some(signature)) = (text(&file["url"]), text(&file["signature"])) else {
        return Ok(None);
    };
    Ok(Some(Found { version, notes: text(&v["notes"]).unwrap_or_default(), url, signature }))
}
/// The signature must be for this file and for this version, so an old file cannot pose as a new one.
fn check(bytes: &[u8], f: &Found, key: &str) -> Result<()> {
    let plain = |s: &str| -> Result<String> {
        String::from_utf8(STANDARD.decode(s.trim()).map_err(odd)?).map_err(odd)
    };
    let signature = Signature::decode(&plain(&f.signature)?).map_err(odd)?;
    PublicKey::decode(&plain(key)?).map_err(odd)?.verify(bytes, &signature, false).map_err(odd)?;
    let signed = signature.trusted_comment().split('\t').find_map(|x| x.strip_prefix("version:"));
    if signed == Some(f.version.as_str()) { Ok(()) } else { Err(odd("version")) }
}
/// Downloads the file, checks it and only then puts it to `to`.
pub async fn fetch(f: &Found, key: &str, to: &Path) -> Result<()> {
    let mut r = client()?.get(&f.url).send().await?.error_for_status()?;
    let mut all = Vec::new();
    while let Some(b) = r.chunk().await? {
        if all.len() + b.len() > MOST {
            return Err(odd("size"));
        }
        all.extend_from_slice(&b);
    }
    check(&all, f, key)?;
    if let Some(d) = to.parent() {
        tokio::fs::create_dir_all(d).await?;
    }
    Ok(tokio::fs::write(to, all).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // Made with `tauri signer`, only for this test.
    const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDhGRURGMTRDNkUyRDMwN0YKUldSL01DMXVUUEh0anhGRDJHby9SMmJSK0RSUDA3Q09nR2JOalZZM0M3R3c0OVdhUkY3cjQwTTcK";
    const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVSL01DMXVUUEh0ajZJVklnaVB3U0U1dkNiS1AwSzVKVnA1aFo3ZC9xR3p3TU4yZEgrajR3eTNCRllzem1vVi9HV0tMZlYwanVqUEp6NWJIQ2l4a29SRWdaRE82VnVBdFFvPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NTYyNjkyCWZpbGU6Zgl2ZXJzaW9uOjkuMC4wCkEzdjFVQlBrenBiNEtvNnBSV0o2QVJHT2hoQmdvUVdROVEySlpHa2M3bkQ2b0w1ZXNFYmlSYlVSRU4yWHhCcmlGSWpMWlB0dVZsTU1TQ0hkVEJHakJ3PT0K";

    async fn serve(answers: Vec<(&'static str, String)>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut b = [0; 2048];
                let n = s.read(&mut b).await.unwrap();
                let ask = String::from_utf8_lossy(&b[..n]).into_owned();
                let body = answers.iter().find(|a| ask.starts_with(&format!("GET {} ", a.0)));
                let body = body.map(|a| a.1.as_str()).unwrap_or_default();
                let head = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length:";
                let _ = s.write_all(format!("{head} {}\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        at
    }
    #[tokio::test]
    async fn only_the_signed_file_of_that_version_is_saved() {
        let files = serve(vec![("/good", "new app".into()), ("/bad", "bad app".into())]).await;
        let list = |version: &str, file: &str| {
            let x = serde_json::json!({ "url": format!("{files}{file}"), "signature": SIGNATURE });
            serde_json::json!({ "version": version, "notes": "New", "platforms": { "android-aarch64": x } })
                .to_string()
        };
        let lists = serve(vec![
            ("/1", list("9.0.0", "/good")),
            ("/2", list("9.0.0", "/bad")),
            ("/3", list("9.0.1", "/good")),
        ])
        .await;
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a/x.apk");
        let look =
            async |n: &str, own: &str| find(&format!("{lists}/{n}"), "android-aarch64", own).await.unwrap();
        assert!(look("1", "9.0.0").await.is_none());
        assert!(look("1", "10.0.0").await.is_none());
        for n in ["2", "3"] {
            let f = look(n, "0.4.0").await.unwrap();
            assert!(fetch(&f, KEY, &to).await.unwrap_err().is("update_invalid"));
            assert!(!to.exists());
        }
        fetch(&look("1", "0.4.0").await.unwrap(), KEY, &to).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"new app");
    }
}
