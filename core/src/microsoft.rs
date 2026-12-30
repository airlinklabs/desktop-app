//! Signing in to Minecraft with a Microsoft account. The person signs in on the page of Microsoft in their browser;
//! this app only gets a token, which stays in the vault of this device.

use crate::error::{Error, Result, err, fail};
use crate::util::{now, random};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The public id of this app at Microsoft, set when it is built. Mojang has to allow it for Minecraft.
pub const APP: &str = match option_env!("AIRLINK_MICROSOFT_APP") {
    Some(id) => id,
    None => "",
};
const SCOPE: &str = "XboxLive.signin offline_access";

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
            microsoft: "https://login.microsoftonline.com/consumers/oauth2/v2.0".into(),
            xbox: "https://user.auth.xboxlive.com".into(),
            xsts: "https://xsts.auth.xboxlive.com".into(),
            minecraft: "https://api.minecraftservices.com".into(),
        }
    }
}
pub struct SignIn {
    pub url: String,
    listener: TcpListener,
    back: String,
    state: String,
    verifier: String,
    app: String,
    places: Places,
}
fn net(e: reqwest::Error) -> Error {
    fail("microsoft_unreachable", Error::from(e).detail)
}
fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", urlencoding::encode(v))).collect::<Vec<_>>().join("&")
}
impl SignIn {
    pub async fn start(app: &str, places: Places) -> Result<Self> {
        if app.is_empty() {
            return Err(err("microsoft_missing"));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let back = format!("http://localhost:{}", listener.local_addr()?.port());
        let state = URL_SAFE_NO_PAD.encode(random::<24>());
        let verifier = URL_SAFE_NO_PAD.encode(random::<48>());
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let query = form(&[
            ("client_id", app),
            ("response_type", "code"),
            ("response_mode", "query"),
            ("redirect_uri", &back),
            ("scope", SCOPE),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ]);
        let url = format!("{}/authorize?{query}", places.microsoft);
        Ok(Self { url, listener, back, state, verifier, app: app.into(), places })
    }
    /// Waits until the browser comes back. `done` is what it shows then.
    pub async fn finish(self, done: &str) -> Result<Account> {
        let code = loop {
            let (mut s, _) = self.listener.accept().await?;
            let mut b = vec![0; 16 << 10];
            let mut n = 0;
            while n < b.len() && !b[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                match tokio::time::timeout(std::time::Duration::from_secs(5), s.read(&mut b[n..])).await {
                    Ok(Ok(x)) if x > 0 => n += x,
                    _ => break,
                }
            }
            let ask = String::from_utf8_lossy(&b[..n]).into_owned();
            let query = ask.strip_prefix("GET /?").and_then(|a| a.split_whitespace().next()).unwrap_or("");
            let value = |key: &str| {
                query
                    .split('&')
                    .find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
                    .and_then(|v| urlencoding::decode(v).ok())
                    .map(|v| v.into_owned())
            };
            // Anything else that finds this port, such as the icon that a browser asks for
            if value("state").as_deref() != Some(self.state.as_str()) {
                let _ = s
                    .write_all(b"HTTP/1.1 404 Not Found\r\nconnection: close\r\ncontent-length: 0\r\n\r\n")
                    .await;
                continue;
            }
            let safe = done.replace('&', "&amp;").replace('<', "&lt;");
            let page = format!(
                "<!doctype html><meta charset=utf-8><meta name=color-scheme content=\"dark light\"><title>Airlink</title><body style=\"font:18px system-ui;display:grid;place-items:center;min-height:90vh\"><p>{safe}"
            );
            let head = "HTTP/1.1 200 OK\r\nconnection: close\r\ncache-control: no-store\r\ncontent-type: text/html\r\ncontent-length:";
            let _ = s.write_all(format!("{head} {}\r\n\r\n{page}", page.len()).as_bytes()).await;
            match (value("code"), value("error")) {
                (Some(c), _) => break c,
                (_, Some(e)) if e == "access_denied" => return Err(err("cancelled")),
                (_, e) => return Err(fail("microsoft_refused", e.unwrap_or_default())),
            }
        };
        let ask = [
            ("client_id", self.app.as_str()),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &self.back),
            ("code_verifier", &self.verifier),
            ("scope", SCOPE),
        ];
        account(&self.places, &ask).await
    }
}
/// The account with a token that is good for a while, asked for again only when the old one ends.
pub async fn renew(a: Account, app: &str, places: &Places) -> Result<Account> {
    if a.until > now() + 600_000 {
        return Ok(a);
    }
    let ask = [
        ("client_id", app),
        ("grant_type", "refresh_token"),
        ("refresh_token", a.refresh.as_str()),
        ("scope", SCOPE),
    ];
    account(places, &ask).await
}
async fn account(p: &Places, ask: &[(&str, &str)]) -> Result<Account> {
    let http = crate::panel::web()?.read_timeout(std::time::Duration::from_secs(30)).build()?;
    let r = http
        .post(format!("{}/token", p.microsoft))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form(ask))
        .send()
        .await
        .map_err(net)?;
    let v: Value = r.json().await.map_err(net)?;
    let (Some(token), Some(refresh)) = (v["access_token"].as_str(), v["refresh_token"].as_str()) else {
        let why = v["error"].as_str().unwrap_or_default();
        return Err(fail(if why == "invalid_grant" { "microsoft_again" } else { "microsoft_refused" }, why));
    };
    let post = async |url: String, body: Value| -> Result<(u16, Value)> {
        let r = http.post(url).header("accept", "application/json").json(&body).send().await.map_err(net)?;
        Ok((r.status().as_u16(), r.json().await.unwrap_or(Value::Null)))
    };
    let (_, xbox) = post(
        format!("{}/user/authenticate", p.xbox),
        json!({
            "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={token}") },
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
        // Mojang did not allow the id of this app yet.
        return Err(fail(if status == 403 { "microsoft_missing" } else { "microsoft_refused" }, status));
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

    /// Answers like Microsoft, Xbox and Mojang, and notes what it was asked.
    async fn fake(
        xsts: &'static str,
        profile: &'static str,
    ) -> (Places, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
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
                    "/token" => r#"{"access_token":"ms","refresh_token":"next"}"#,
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
    async fn visit(url: &str) -> String {
        let at = url.strip_prefix("http://localhost:").unwrap();
        let (port, path) = at.split_once('/').unwrap();
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port.parse().unwrap())).await.unwrap();
        s.write_all(format!("GET /{path} HTTP/1.1\r\nhost: localhost\r\n\r\n").as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out
    }
    #[tokio::test]
    async fn signs_in_through_the_browser() {
        let (places, mut asked) = fake(XSTS, r#"{"id":"0011","name":"Alex"}"#).await;
        let s = SignIn::start("app-id", places).await.unwrap();
        assert!(s.url.contains("client_id=app-id") && s.url.contains("code_challenge_method=S256"));
        let (back, state) = (s.back.clone(), s.state.clone());
        let task = tokio::spawn(s.finish("Fertig <b>"));
        // Another page cannot hand in a code of its own.
        assert!(visit(&format!("{back}/?code=evil&state=x")).await.starts_with("HTTP/1.1 404"));
        assert!(visit(&format!("{back}/?code=good&state={state}")).await.contains("Fertig &lt;b>"));
        let a = task.await.unwrap().unwrap();
        assert_eq!(
            (a.name.as_str(), a.uuid.as_str(), a.refresh.as_str(), a.access.as_str()),
            ("Alex", "0011", "next", "game")
        );
        let mut all = vec![];
        while let Ok(x) = asked.try_recv() {
            all.push(x);
        }
        assert!(all[0].contains("code=good") && all[0].contains("code_verifier="));
        assert!(all[1].contains("d=ms"));
        assert!(all[3].contains("XBL3.0 x=77;xsts"));
        assert!(all[4].to_lowercase().contains("authorization: bearer game"));
        // Still good, so nobody is asked.
        renew(a, "app-id", &Places::default()).await.unwrap();
    }
    #[tokio::test]
    async fn says_what_is_missing() {
        let old = || Account { refresh: "old".into(), ..Default::default() };
        let (p, _r) = fake(XSTS, "").await;
        assert!(renew(old(), "a", &p).await.err().unwrap().is("mc_not_bought"));
        let (p, _r) = fake(r#"{"XErr":2148916233}"#, "").await;
        assert!(renew(old(), "a", &p).await.err().unwrap().is("xbox_no_profile"));
        assert!(SignIn::start("", Places::default()).await.err().unwrap().is("microsoft_missing"));
    }
}
