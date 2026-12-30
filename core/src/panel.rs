//! The Airlink panel: signing the app in, requests, and consoles.

use crate::error::{Result, err, fail};
use crate::term::{In, Note, Output};
use crate::util::{id, join};
use crate::vault::Panel;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Method, Response, header};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, ServerName, UnixTime};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
pub fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// Trusts what the system trusts, the authority of the panel, and the one certificate that the person accepted.
#[derive(Debug)]
struct Verifier {
    usual: Arc<WebPkiServerVerifier>,
    pin: Option<String>,
}
impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self.pin.as_ref().is_some_and(|p| *p == sha(cert)) {
            return Ok(ServerCertVerified::assertion());
        }
        self.usual.verify_server_cert(cert, chain, name, ocsp, now)
    }
    // The server must hold the key of its certificate in any case.
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.usual.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.usual.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.usual.supported_verify_schemes()
    }
}
/// Refuses every certificate and only remembers it, so a person can compare its fingerprint. Nothing is ever sent.
#[derive(Debug)]
struct Look(Arc<WebPkiServerVerifier>, Mutex<Option<String>>);
impl ServerCertVerifier for Look {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *crate::util::lock(&self.1) = Some(sha(cert));
        Err(rustls::Error::General("only looking".into()))
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}
#[cfg(not(target_os = "android"))]
pub(crate) fn system_roots() -> Vec<CertificateDer<'static>> {
    rustls_native_certs::load_native_certs().certs
}
/// Android keeps one file for each authority. Newer versions have them in a part that is updated on its own.
#[cfg(target_os = "android")]
pub(crate) fn system_roots() -> Vec<CertificateDer<'static>> {
    let dirs = ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"];
    let files = dirs.iter().find_map(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    files
        .filter_map(|f| std::fs::read(f.path()).ok())
        .flat_map(|b| CertificateDer::pem_slice_iter(&b).filter_map(Result::ok).collect::<Vec<_>>())
        .collect()
}
fn verifier(ca: Option<&str>) -> Result<Arc<WebPkiServerVerifier>> {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(system_roots());
    if let Some(ca) = ca {
        for c in CertificateDer::pem_slice_iter(ca.as_bytes()) {
            let c = c.map_err(|e| fail("panel_certificate", e))?;
            roots.add(c).map_err(|e| fail("panel_certificate", e))?;
        }
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .map_err(|e| fail("panel_certificate", e))
}
fn tls(v: Arc<dyn ServerCertVerifier>) -> Result<ClientConfig> {
    Ok(ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| fail("panel_certificate", e))?
        .dangerous()
        .with_custom_certificate_verifier(v)
        .with_no_client_auth())
}
/// Fingerprint of the certificate that a panel shows.
pub async fn certificate(url: &str) -> Result<String> {
    let u = reqwest::Url::parse(url).map_err(|e| fail("invalid_url", e))?;
    let host = u.host_str().ok_or_else(|| err("invalid_url"))?.trim_matches(['[', ']']).to_owned();
    let look = Arc::new(Look(verifier(None)?, Mutex::default()));
    let work = async {
        let tcp =
            tokio::net::TcpStream::connect((host.as_str(), u.port_or_known_default().unwrap_or(443))).await?;
        let name = ServerName::try_from(host.clone()).map_err(|e| fail("invalid_url", e))?;
        let _ = tokio_rustls::TlsConnector::from(Arc::new(tls(look.clone())?)).connect(name, tcp).await;
        Ok::<(), crate::error::Error>(())
    };
    tokio::time::timeout(Duration::from_secs(10), work).await.map_err(|_| err("timeout"))??;
    let print = crate::util::lock(&look.1).take();
    print.ok_or_else(|| err("panel_certificate"))
}

/// `panel.example.com` becomes `https://panel.example.com`. Only this computer and private networks may go without TLS.
pub fn address(text: &str) -> Result<String> {
    let text = text.trim();
    let full = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
    let u = reqwest::Url::parse(&full).map_err(|e| fail("invalid_url", e))?;
    let host = u.host_str().ok_or_else(|| err("invalid_url"))?.trim_matches(['[', ']']).to_owned();
    if !u.username().is_empty() || u.password().is_some() {
        return Err(err("invalid_url"));
    }
    match u.scheme() {
        "https" => {}
        "http" => {
            use std::net::IpAddr;
            let near = match host.parse::<IpAddr>() {
                Ok(IpAddr::V4(i)) => i.is_loopback() || i.is_private(),
                Ok(IpAddr::V6(i)) => i.is_loopback() || i.is_unique_local(),
                Err(_) => host == "localhost",
            };
            if !near {
                return Err(err("https_needed"));
            }
        }
        _ => return Err(err("invalid_url")),
    }
    Ok(u.origin().ascii_serialization())
}

/// Where requests about one server go: to its node, or through the panel.
#[derive(Clone)]
struct Way {
    base: String,
    token: String,
    direct: bool,
    until: std::time::Instant,
}
pub struct Client {
    pub panel: Panel,
    http: reqwest::Client,
    tls: Arc<ClientConfig>,
    ways: Mutex<std::collections::HashMap<String, Way>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Access {
    direct_url: Option<String>,
    token: String,
}
pub async fn check(r: Response) -> Result<Response> {
    if r.status().is_success() {
        return Ok(r);
    }
    let status = r.status().as_u16();
    let text = r.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let mut e = match v["code"].as_str() {
        Some(c) => fail(c, v["title"].as_str().unwrap_or_default()),
        None if status == 404 => err("panel_too_old"),
        None if (502..=504).contains(&status) => err("panel_unavailable"),
        None => fail("panel_error", format!("HTTP {status}")),
    };
    e.params = v["params"].clone();
    Err(e)
}

/// Requests to ordinary websites, with the certificates that the system trusts.
pub fn web() -> Result<reqwest::ClientBuilder> {
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls(verifier(None)?)?)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("AirlinkDesktop/", env!("CARGO_PKG_VERSION"))))
}
impl Client {
    pub fn new(panel: Panel) -> Result<Self> {
        let config =
            tls(Arc::new(Verifier { usual: verifier(panel.ca.as_deref())?, pin: panel.pin.clone() }))?;
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(config.clone())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            // A redirect could lead a key to another address.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("AirlinkDesktop/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { panel, http, tls: Arc::new(config), ways: Mutex::default() })
    }
    /// One request to the API of the panel. `path` starts behind `/api/v1`.
    pub async fn api(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let url = reqwest::Url::parse(&format!("{}/api/v1{path}", self.panel.url))
            .map_err(|e| fail("invalid_url", e))?;
        if !path.starts_with('/') || !url.path().starts_with("/api/v1/") {
            return Err(err("invalid_url"));
        }
        let method: Method = method.parse().map_err(|e| fail("invalid_url", e))?;
        for again in [true, false] {
            let mut r = self.http.request(method.clone(), url.clone()).timeout(Duration::from_secs(60));
            if !self.panel.token.is_empty() {
                r = r.bearer_auth(&self.panel.token);
            }
            if let Some(b) = body {
                r = r.json(b);
            }
            let r = r.send().await?;
            if again && let Some(wait) = retry_after(&r) {
                tokio::time::sleep(wait).await;
                continue;
            }
            let b = check(r).await?.bytes().await?;
            return Ok(if b.is_empty() { Value::Null } else { serde_json::from_slice(&b)? });
        }
        Err(err("rate_limited"))
    }
    pub async fn bytes(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        let url = format!("{}/api/v1{path}", self.panel.url);
        let r =
            self.http.get(url).bearer_auth(&self.panel.token).timeout(Duration::from_secs(15)).send().await?;
        let mut r = check(r).await?;
        let mut all = vec![];
        while let Some(b) = r.chunk().await? {
            all.extend_from_slice(&b);
            if all.len() > max {
                return Err(err("panel_error"));
            }
        }
        Ok(all)
    }
    /// Straight to the node if it can be reached, which is faster and spares the panel.
    async fn way(&self, server: &str) -> Result<Way> {
        if let Some(w) = crate::util::lock(&self.ways).get(server)
            && w.until > std::time::Instant::now()
        {
            return Ok(w.clone());
        }
        let a: Access =
            serde_json::from_value(self.api("POST", &format!("/servers/{server}/connect"), None).await?)?;
        let secure = |u: &str| u.starts_with("https:") || self.panel.url.starts_with("http:");
        let mut way = Way {
            base: format!("{}/api/v1/servers/{server}", self.panel.url),
            token: self.panel.token.clone(),
            direct: false,
            until: std::time::Instant::now() + Duration::from_secs(300),
        };
        if let Some(d) = a.direct_url.filter(|u| secure(u)) {
            // Any answer of the node will do, also a refusal: this only looks whether the way is open.
            let probe = self
                .http
                .get(format!("{d}/files/stat?path="))
                .bearer_auth(&a.token)
                .timeout(Duration::from_millis(2500))
                .send()
                .await;
            if probe.is_ok_and(|r| r.status().as_u16() < 500 && r.status().as_u16() != 401) {
                // Tokens end after a minute. The rest is reserve for slow requests.
                let until = std::time::Instant::now() + Duration::from_secs(40);
                way = Way { base: d, token: a.token, direct: true, until };
            }
        }
        crate::util::lock(&self.ways).insert(server.into(), way.clone());
        Ok(way)
    }
    /// A request about the files of a server. `make` may be called again after a refusal for too many requests.
    pub async fn node(
        &self,
        server: &str,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        make: impl Fn(reqwest::RequestBuilder) -> reqwest::RequestBuilder + Send,
    ) -> Result<Response> {
        let mut tries = 0;
        loop {
            let w = self.way(server).await?;
            let r = self.http.request(method.clone(), format!("{}{path}", w.base)).query(query);
            let r = make(r).bearer_auth(&w.token).send().await;
            tries += 1;
            match r {
                Ok(r) if tries < 6 && retry_after(&r).is_some() => {
                    tokio::time::sleep(retry_after(&r).unwrap_or_default()).await;
                }
                // The node is gone or no longer accepts the token: take the way through the panel.
                Ok(r) if tries < 3 && w.direct && r.status().as_u16() == 401 => self.forget(server),
                Err(e) if tries < 3 && w.direct && e.is_connect() => self.forget(server),
                r => return check(r?).await,
            }
        }
    }
    fn forget(&self, server: &str) {
        crate::util::lock(&self.ways).remove(server);
    }

    async fn socket(&self, url: &str, token: &str, wait: Duration) -> Result<Socket> {
        let url = url.replacen("http", "ws", 1);
        let mut r = url.into_client_request().map_err(|e| fail("invalid_url", e))?;
        let value =
            header::HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| err("invalid_url"))?;
        r.headers_mut().insert(header::AUTHORIZATION, value);
        let c = Connector::Rustls(self.tls.clone());
        let work = tokio_tungstenite::connect_async_tls_with_config(r, None, true, Some(c));
        match tokio::time::timeout(wait, work).await {
            Err(_) => Err(err("timeout")),
            Ok(Ok((ws, _))) => Ok(ws),
            Ok(Err(tokio_tungstenite::tungstenite::Error::Http(r))) => {
                let v: Value =
                    r.body().as_ref().and_then(|b| serde_json::from_slice(b).ok()).unwrap_or_default();
                Err(v["code"].as_str().map_or_else(|| fail("panel_error", r.status()), err))
            }
            Ok(Err(e)) => Err(fail("panel_unreachable", e)),
        }
    }

    /// The serial line of a virtual machine as a terminal.
    pub async fn serial(&self, vm: &str, mut rx: mpsc::Receiver<In>, out: Output) -> Result<Option<u32>> {
        let url = format!("{}/api/v1/vms/{vm}/console", self.panel.url);
        let mut ws = self.socket(&url, &self.panel.token, Duration::from_secs(15)).await?;
        let mut live = false;
        let mut beat = tokio::time::interval(Duration::from_secs(25));
        loop {
            tokio::select! {
                m = async { out.flow.room().await; ws.next().await } => match m {
                    Some(Ok(Message::Binary(b))) => out.data(b),
                    Some(Ok(Message::Text(_))) => {
                        live = true;
                        out.note(Note::Live);
                    }
                    Some(Ok(Message::Close(c))) => {
                        let why = c.map(|c| c.reason.to_string()).filter(|c| !c.is_empty());
                        return Err(err(why.as_deref().unwrap_or("vm_off")));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => return Err(err("connection_lost")),
                },
                m = rx.recv() => match m {
                    // Old output can contain questions to the terminal. Answers to them must not be typed into the machine.
                    Some(In::Data(b)) if live => {
                        for part in b.chunks(16 << 10) {
                            let part = Message::Binary(b.slice_ref(part));
                            ws.send(part).await.map_err(|e| fail("connection_lost", e))?;
                        }
                    }
                    // A serial line has no size.
                    Some(_) => {}
                    None => return Ok(None),
                },
                _ = beat.tick() => {
                    let _ = ws.send(Message::Ping(Default::default())).await;
                }
            }
        }
    }

    /// The screen of a virtual machine. Raw VNC (the RFB protocol) goes both ways between the panel and the
    /// viewer in the window; this only carries the bytes and understands none of them.
    pub async fn screen(&self, vm: &str, mut rx: mpsc::Receiver<In>, out: Output) -> Result<Option<u32>> {
        let url = format!("{}/api/v1/vms/{vm}/screen", self.panel.url);
        let mut ws = self.socket(&url, &self.panel.token, Duration::from_secs(15)).await?;
        out.note(Note::Live);
        // A phone that changes its network gets no word that the old connection is dead. Missing answers tell.
        let mut beat = tokio::time::interval(Duration::from_secs(5));
        let mut heard = tokio::time::Instant::now();
        loop {
            tokio::select! {
                m = async { out.flow.room().await; ws.next().await } => { heard = tokio::time::Instant::now(); match m {
                    Some(Ok(Message::Binary(b))) => out.data(b),
                    Some(Ok(Message::Close(c))) => {
                        let why = c.map(|c| c.reason.to_string()).filter(|c| !c.is_empty());
                        return Err(err(why.as_deref().unwrap_or("vm_off")));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => return Err(err("connection_lost")),
                }},
                m = rx.recv() => match m {
                    Some(In::Data(b)) => {
                        for part in b.chunks(16 << 10) {
                            let part = Message::Binary(b.slice_ref(part));
                            ws.send(part).await.map_err(|e| fail("connection_lost", e))?;
                        }
                    }
                    // A screen has no terminal size.
                    Some(_) => {}
                    None => return Ok(None),
                },
                _ = beat.tick() => {
                    if heard.elapsed() > Duration::from_secs(20) {
                        return Err(err("connection_lost"));
                    }
                    let _ = ws.send(Message::Ping(Default::default())).await;
                }
            }
        }
    }

    /// The console of a server or website. It continues where it stopped after a break, and only ends on request.
    pub async fn console(
        &self,
        server: &str,
        mut rx: mpsc::Receiver<In>,
        out: Output,
    ) -> Result<Option<u32>> {
        let (mut last, mut run, mut tries, mut no_direct) = (0u64, String::new(), 0u32, false);
        loop {
            out.note(Note::Link { link: if tries > 1 { "offline" } else { "connecting" } });
            let r = self
                .console_once(server, &mut rx, &out, &mut last, &mut run, &mut tries, &mut no_direct)
                .await;
            match r {
                Ok(()) => return Ok(None),
                Err(e)
                    if ["not_found", "forbidden", "invalid_api_key", "server_suspended"]
                        .contains(&&*e.code) =>
                {
                    return Err(e);
                }
                Err(_) => {}
            }
            let wait = Duration::from_millis((400u64 << tries.min(6)).min(15_000));
            tries += 1;
            // What is typed meanwhile is not sent later, when nobody expects it any more.
            let quiet = async { while rx.recv().await.is_some() {} };
            let _ = tokio::time::timeout(wait, quiet).await;
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn console_once(
        &self,
        server: &str,
        rx: &mut mpsc::Receiver<In>,
        out: &Output,
        last: &mut u64,
        run: &mut String,
        tries: &mut u32,
        no_direct: &mut bool,
    ) -> Result<()> {
        let path = format!("/servers/{server}/connect");
        let a: Access = serde_json::from_value(self.api("POST", &path, None).await?)?;
        let secure = |u: &String| u.starts_with("https:") || self.panel.url.starts_with("http:");
        let direct = a.direct_url.filter(secure).filter(|_| !*no_direct);
        let mut ws = match &direct {
            Some(d) => {
                match self
                    .socket(&format!("{d}/console?after={last}"), &a.token, Duration::from_millis(2500))
                    .await
                {
                    Ok(ws) => ws,
                    Err(e) => {
                        *no_direct = true;
                        *tries = 0;
                        return Err(e);
                    }
                }
            }
            None => {
                let url = format!("{}/api/v1/servers/{server}/console?after={last}", self.panel.url);
                self.socket(&url, &self.panel.token, Duration::from_secs(10)).await?
            }
        };
        // A fresh token shortly before the old one ends keeps a direct connection open.
        let mut renew = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(30),
            Duration::from_secs(30),
        );
        loop {
            tokio::select! {
                m = ws.next() => {
                    let text = match m {
                        Some(Ok(Message::Text(t))) => t,
                        Some(Ok(Message::Close(c))) => {
                            let why = c.map(|c| c.reason.to_string()).filter(|c| !c.is_empty());
                            return Err(err(why.as_deref().unwrap_or("connection_lost")));
                        }
                        Some(Ok(_)) => continue,
                        Some(Err(_)) | None => return Err(err("connection_lost")),
                    };
                    let mut m: Value = serde_json::from_str(&text)?;
                    if m["t"] == "hello" {
                        *tries = 0;
                        let now = m["run"].as_str().unwrap_or_default().to_owned();
                        let fresh = now != *run;
                        let none = m["lines"].as_array().is_none_or(Vec::is_empty);
                        let before = !run.is_empty() && *last > 0;
                        *run = now;
                        // A restarted daemon counts from the start again.
                        if fresh && before && none {
                            *last = 0;
                            return Err(err("connection_lost"));
                        }
                        m["fresh"] = fresh.into();
                        out.note(Note::Link { link: if direct.is_some() { "direct" } else { "relay" } });
                    }
                    if let Some(n) = m["lines"].as_array().and_then(|l| l.last()).and_then(|l| l["s"].as_u64()) {
                        *last = n;
                    }
                    out.note(Note::Console { message: m });
                }
                m = rx.recv() => match m {
                    Some(In::Data(b)) => {
                        let m = json!({ "t": "command", "text": String::from_utf8_lossy(&b) });
                        ws.send(Message::text(m.to_string())).await.map_err(|e| fail("connection_lost", e))?;
                    }
                    Some(In::Size(..)) => {}
                    None => return Ok(()),
                },
                _ = renew.tick() => {
                    let _ = ws.send(Message::Ping(Default::default())).await;
                    if direct.is_some() && let Ok(v) = self.api("POST", &path, None).await {
                        let m = json!({ "t": "auth", "token": v["token"] });
                        let _ = ws.send(Message::text(m.to_string())).await;
                    }
                }
            }
        }
    }
}
fn retry_after(r: &Response) -> Option<Duration> {
    if r.status().as_u16() != 429 {
        return None;
    }
    let s = r.headers().get(header::RETRY_AFTER).and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(2);
    Some(Duration::from_secs(u64::min(s, 60)) + Duration::from_millis(200))
}

/// A sign-in that waits for a person in the browser.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Linking {
    pub url: String,
    /// Shown in the app and in the browser, so both can be compared.
    pub code: String,
    #[serde(skip)]
    id: String,
    #[serde(skip)]
    secret: String,
    #[serde(skip)]
    pin: Option<String>,
    #[serde(skip)]
    pub base: String,
}
pub async fn link(base: &str, pin: Option<String>, device: &str) -> Result<Linking> {
    let secret = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(crate::util::random::<32>());
    let c = Client::new(Panel { url: base.into(), pin: pin.clone(), ..Default::default() })?;
    let r = c
        .api(
            "POST",
            "/desktop/links",
            Some(&json!({ "device": device, "challenge": sha(secret.as_bytes()) })),
        )
        .await?;
    let text = |k: &str| r[k].as_str().map(str::to_owned).ok_or_else(|| err("panel_error"));
    let code = text("code")?;
    if code.len() > 20 || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(err("panel_error"));
    }
    Ok(Linking {
        url: format!("{base}/connect-app?code={code}"),
        code,
        id: text("id")?,
        secret,
        pin,
        base: base.into(),
    })
}
impl Linking {
    /// Waits until the person agreed in the browser.
    pub async fn wait(&self) -> Result<Panel> {
        let c = Client::new(Panel { url: self.base.clone(), pin: self.pin.clone(), ..Default::default() })?;
        let body = json!({ "id": self.id, "secret": self.secret });
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let r = match c.api("POST", "/desktop/links/claim", Some(&body)).await {
                Ok(r) => r,
                // A short break of the network does not end it.
                Err(e) if e.is("panel_unreachable") || e.is("timeout") => continue,
                Err(e) => return Err(e),
            };
            if r["state"] != "ready" {
                continue;
            }
            return granted(&r, &self.base, self.pin.clone());
        }
    }
}
fn granted(r: &Value, base: &str, pin: Option<String>) -> Result<Panel> {
    let text = |k: &str| r[k].as_str().map(str::to_owned);
    // With its authority known, the panel may renew its certificate. Without, the accepted one counts.
    let ca = text("ca").filter(|c| !c.is_empty() && verifier(Some(c)).is_ok());
    Ok(Panel {
        id: id(),
        name: text("panel").unwrap_or_default(),
        url: base.into(),
        user: text("user").unwrap_or_default(),
        token: text("key").ok_or_else(|| err("panel_error"))?,
        key_id: text("keyId"),
        pin: if ca.is_some() { None } else { pin },
        ca,
    })
}
/// Gets a key for a ticket that the person made in the panel.
pub async fn claim(base: &str, ticket: &str, pin: Option<String>, device: &str) -> Result<Panel> {
    let c = Client::new(Panel { url: base.into(), pin: pin.clone(), ..Default::default() })?;
    let body = json!({ "ticket": ticket, "device": device });
    granted(&c.api("POST", "/desktop/connect/claim", Some(&body)).await?, base, pin)
}
/// Whether a panel answers there, asked without telling it anything.
pub async fn speaks(base: &str) -> bool {
    let Ok(c) = Client::new(Panel { url: base.into(), ..Default::default() }) else { return false };
    let r = c.http.get(format!("{base}/health/live")).timeout(Duration::from_secs(4)).send().await;
    r.is_ok_and(|r| r.status().is_success())
}
/// The path of a file of a server, without a slash in front, as the node expects it.
pub fn inner(path: &str) -> &str {
    path.trim_start_matches('/')
}
pub fn child(dir: &str, name: &str) -> String {
    join(inner(dir), name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        assert_eq!(address("panel.example.com").unwrap(), "https://panel.example.com");
        assert_eq!(
            address(" https://p.example.com:8443/servers?x=1 ").unwrap(),
            "https://p.example.com:8443"
        );
        assert_eq!(address("http://192.168.1.4:8080").unwrap(), "http://192.168.1.4:8080");
        assert_eq!(address("http://localhost:1").unwrap(), "http://localhost:1");
        assert!(address("http://panel.example.com").unwrap_err().is("https_needed"));
        for bad in ["ftp://x", "https://user:pw@x", "", "javascript:alert(1)"] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }
    #[tokio::test]
    async fn requests_stay_in_the_api() {
        let p = Panel { url: "http://127.0.0.1:1".into(), token: "t".into(), ..Default::default() };
        let c = Client::new(p).unwrap();
        for bad in ["servers", "/../../health", "@evil.example/x"] {
            assert!(c.api("GET", bad, None).await.unwrap_err().is("invalid_url"), "{bad}");
        }
    }
}
