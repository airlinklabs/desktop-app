//! Signing in to Minecraft with a Microsoft account. The person enters a code on the page of Microsoft in their
//! browser; this app only gets a token, which stays in the vault of this device.

use crate::error::{Error, Result, err, fail};
use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// The public id of the official Minecraft launcher. Airlink has no own one, for which Microsoft wants a directory
/// and Mojang a review. Microsoft therefore shows the name of the launcher, and can end this at any time.
const APP: &str = "00000000402b5328";
const SCOPE: &str = "service::user.auth.xboxlive.com::MBI_SSL";

/// Stays on this device: the token changes with each use, so two devices cannot share it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub name: String,
    pub uuid: String,
    pub refresh: String,
    /// For the game, good for a day
    pub access: String,
    pub until: u64,
}
pub struct Places {
    pub microsoft: String,
    pub xbox: String,
    pub xsts: String,
    pub minecraft: String,
}
impl Default for Places {
    fn default() -> Self {
        Self {
            microsoft: "https://login.live.com".into(),
            xbox: "https://user.auth.xboxlive.com".into(),
            xsts: "https://xsts.auth.xboxlive.com".into(),
            minecraft: "https://api.minecraftservices.com".into(),
        }
    }
}
pub struct SignIn {
    /// The page of Microsoft, with the code filled in
    pub url: String,
    pub code: String,
    device: String,
    wait: Duration,
    until: u64,
    places: Places,
}
fn net(e: reqwest::Error) -> Error {
    fail("microsoft_unreachable", Error::from(e).detail)
}
fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", urlencoding::encode(v))).collect::<Vec<_>>().join("&")
}
fn client() -> Result<reqwest::Client> {
    Ok(crate::panel::web()?.read_timeout(Duration::from_secs(30)).build()?)
}
async fn ask(url: String, pairs: &[(&str, &str)]) -> Result<Value> {
    let r = client()?
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form(pairs))
        .send()
        .await
        .map_err(net)?;
    r.json().await.map_err(net)
}
impl SignIn {
    pub async fn start(places: Places) -> Result<Self> {
        let pairs = [("client_id", APP), ("scope", SCOPE), ("response_type", "device_code")];
        let v = ask(format!("{}/oauth20_connect.srf", places.microsoft), &pairs).await?;
        let (Some(page), Some(code), Some(device)) =
            (v["verification_uri"].as_str(), v["user_code"].as_str(), v["device_code"].as_str())
        else {
            return Err(fail("microsoft_refused", v["error"].as_str().unwrap_or_default()));
        };
        // It opens in the browser, so it must be what it claims to be.
        if !["https://www.microsoft.com/", "https://microsoft.com/", "https://login.live.com/"]
            .iter()
            .any(|p| page.starts_with(p))
        {
            return Err(fail("microsoft_refused", "page"));
        }
        Ok(Self {
            url: format!("{page}?otc={}", urlencoding::encode(code)),
            code: code.into(),
            device: device.into(),
            wait: Duration::from_secs(v["interval"].as_u64().unwrap_or(5).clamp(1, 60)),
            until: now() + v["expires_in"].as_u64().unwrap_or(900) * 1000,
            places,
        })
    }
    /// Waits until the person has signed in on the page.
    pub async fn finish(mut self) -> Result<Account> {
        let pairs = [("client_id", APP), ("grant_type", "device_code"), ("device_code", &*self.device)];
        while now() < self.until {
            tokio::time::sleep(self.wait).await;
            // A short break of the network does not end the sign-in.
            let Ok(v) = ask(format!("{}/oauth20_token.srf", self.places.microsoft), &pairs).await else {
                continue;
            };
            match v["error"].as_str() {
                None => return account(&self.places, &v).await,
                Some("authorization_pending") => {}
                Some("slow_down") => self.wait += Duration::from_secs(5),
                Some("authorization_declined" | "access_denied") => return Err(err("cancelled")),
                Some("expired_token" | "code_expired") => break,
                Some(e) => return Err(fail("microsoft_refused", e)),
            }
        }
        Err(err("microsoft_late"))
    }
}
/// The account with a token that is good for a while, asked for again only when the old one ends.
pub async fn renew(a: Account, places: &Places) -> Result<Account> {
    if a.until > now() + 600_000 {
        return Ok(a);
    }
    let pairs = [
        ("client_id", APP),
        ("grant_type", "refresh_token"),
        ("refresh_token", a.refresh.as_str()),
        ("scope", SCOPE),
    ];
    let v = ask(format!("{}/oauth20_token.srf", places.microsoft), &pairs).await?;
    account(places, &v).await
}
/// Asks Xbox and then Mojang who this is. Fails for an account that does not own the game.
async fn account(p: &Places, v: &Value) -> Result<Account> {
    let (Some(token), Some(refresh)) = (v["access_token"].as_str(), v["refresh_token"].as_str()) else {
        let why = v["error"].as_str().unwrap_or_default();
        return Err(fail(if why == "invalid_grant" { "microsoft_again" } else { "microsoft_refused" }, why));
    };
    let http = client()?;
    let post = async |url: String, body: Value| -> Result<(u16, Value)> {
        let r = http.post(url).header("accept", "application/json").json(&body).send().await.map_err(net)?;
        Ok((r.status().as_u16(), r.json().await.unwrap_or(Value::Null)))
    };
    let (_, xbox) = post(
        format!("{}/user/authenticate", p.xbox),
        json!({
            "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("t={token}") },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT",
        }),
    )
    .await?;
    let xbox = xbox["Token"].as_str().ok_or_else(|| fail("microsoft_refused", "xbox"))?;
    let (_, xsts) = post(
        format!("{}/xsts/authorize", p.xsts),
        json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbox] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT",
        }),
    )
    .await?;
    let user = xsts["DisplayClaims"]["xui"][0]["uhs"].as_str();
    let (Some(token), Some(user)) = (xsts["Token"].as_str(), user) else {
        return Err(match xsts["XErr"].as_u64() {
            Some(2_148_916_233) => err("xbox_no_profile"),
            Some(2_148_916_238) => err("xbox_child"),
            e => fail("microsoft_refused", e.unwrap_or_default()),
        });
    };
    let (status, game) = post(
        format!("{}/authentication/login_with_xbox", p.minecraft),
        json!({ "identityToken": format!("XBL3.0 x={user};{token}") }),
    )
    .await?;
    let Some(access) = game["access_token"].as_str() else {
        return Err(fail("microsoft_refused", status));
    };
    let r = http
        .get(format!("{}/minecraft/profile", p.minecraft))
        .bearer_auth(access)
        .send()
        .await
        .map_err(net)?;
    if r.status().as_u16() == 404 {
        return Err(err("mc_not_bought"));
    }
    let me: Value = r.json().await.map_err(net)?;
    let (Some(name), Some(uuid)) = (me["name"].as_str(), me["id"].as_str()) else {
        return Err(fail("microsoft_refused", "profile"));
    };
    Ok(Account {
        name: name.into(),
        uuid: uuid.into(),
        refresh: refresh.into(),
        access: access.into(),
        until: now() + game["expires_in"].as_u64().unwrap_or(3600) * 1000,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Answers like Microsoft, Xbox and Mojang, and notes what it was asked.
    async fn fake(
        xsts: &'static str,
        profile: &'static str,
    ) -> (Places, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut waiting = true;
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut all = String::new();
                let mut b = [0; 4096];
                loop {
                    let n = s.read(&mut b).await.unwrap();
                    all += &String::from_utf8_lossy(&b[..n]);
                    let Some((head, body)) = all.split_once("\r\n\r\n") else { continue };
                    let head = head.to_lowercase();
                    let size = head.split("content-length: ").nth(1).and_then(|x| x.lines().next());
                    if n == 0 || body.len() >= size.map_or(0, |x| x.parse().unwrap()) {
                        break;
                    }
                }
                let path = all.split_whitespace().nth(1).unwrap().to_owned();
                let body = match path.as_str() {
                    "/oauth20_connect.srf" => {
                        r#"{"user_code":"AB12","device_code":"dev","verification_uri":"https://www.microsoft.com/link","interval":1,"expires_in":60}"#
                    }
                    "/oauth20_token.srf" if waiting => {
                        waiting = false;
                        r#"{"error":"authorization_pending"}"#
                    }
                    "/oauth20_token.srf" => r#"{"access_token":"ms","refresh_token":"next"}"#,
                    "/user/authenticate" => r#"{"Token":"xbl"}"#,
                    "/xsts/authorize" => xsts,
                    "/authentication/login_with_xbox" => r#"{"access_token":"game","expires_in":86400}"#,
                    _ => profile,
                };
                let code = if body.is_empty() { "404 Not Found" } else { "200 OK" };
                let _ = tx.send(all);
                let head =
                    format!("HTTP/1.1 {code}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n", body.len());
                let _ = s.write_all((head + body).as_bytes()).await;
            }
        });
        let places = Places { microsoft: at.clone(), xbox: at.clone(), xsts: at.clone(), minecraft: at };
        (places, rx)
    }
    const XSTS: &str = r#"{"Token":"xsts","DisplayClaims":{"xui":[{"uhs":"77"}]}}"#;
    #[tokio::test]
    async fn signs_in_with_a_code() {
        let (places, mut asked) = fake(XSTS, r#"{"id":"0011","name":"Alex"}"#).await;
        let s = SignIn::start(places).await.unwrap();
        assert_eq!((s.url.as_str(), s.code.as_str()), ("https://www.microsoft.com/link?otc=AB12", "AB12"));
        let a = s.finish().await.unwrap();
        assert_eq!(
            (a.name.as_str(), a.uuid.as_str(), a.refresh.as_str(), a.access.as_str()),
            ("Alex", "0011", "next", "game")
        );
        let mut all = vec![];
        while let Ok(x) = asked.try_recv() {
            all.push(x);
        }
        // Once too early, and then with success
        assert!(all[1].contains("device_code=dev") && all[2].contains("device_code=dev"));
        assert!(all[3].contains("t=ms"));
        assert!(all[5].contains("XBL3.0 x=77;xsts"));
        assert!(all[6].to_lowercase().contains("authorization: bearer game"));
        // Still good, so nobody is asked.
        renew(a, &Places::default()).await.unwrap();
    }
    #[tokio::test]
    async fn says_what_is_missing() {
        let ms = json!({ "access_token": "ms", "refresh_token": "next" });
        let (p, _r) = fake(XSTS, "").await;
        assert!(account(&p, &ms).await.err().unwrap().is("mc_not_bought"));
        let (p, _r) = fake(r#"{"XErr":2148916233}"#, "").await;
        assert!(account(&p, &ms).await.err().unwrap().is("xbox_no_profile"));
        let old = json!({ "error": "invalid_grant" });
        assert!(account(&p, &old).await.err().unwrap().is("microsoft_again"));
    }
    /// What Microsoft really answers: `cargo test -p airlink-desktop-core real_code -- --ignored`
    #[tokio::test]
    #[ignore = "asks Microsoft"]
    async fn real_code() {
        let s = SignIn::start(Places::default()).await.unwrap();
        println!("{}", s.url);
        let pairs = [("client_id", APP), ("grant_type", "device_code"), ("device_code", &*s.device)];
        let v = ask(format!("{}/oauth20_token.srf", s.places.microsoft), &pairs).await.unwrap();
        assert_eq!(v["error"], "authorization_pending");
    }
}
