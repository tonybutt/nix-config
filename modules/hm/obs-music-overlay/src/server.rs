//! HTTP server for the overlay: serves `/` and `/state.json` on loopback.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::art::{ArtProxy, Image};
use crate::heart::HeartHandle;
use crate::jam::{JamLink, JamStore};
use crate::listen::TempoHandle;
use crate::state::{Level, MusicState};
use crate::steps::StepsHandle;
use crate::stock::Stocks;
use crate::tempo::BpmRange;
use crate::track::ArtId;

const JSON: &str = "application/json";
const HTML: &str = "text/html; charset=utf-8";
const SVG: &str = "image/svg+xml";
const NO_STORE: &str = "no-store";
const ART_CACHE: &str = "max-age=86400";

/// Failure to start the server.
#[derive(Debug, Error)]
pub enum ServerError {
    /// The loopback port could not be bound.
    #[error("binding 127.0.0.1:{port}")]
    Bind {
        /// Port that was requested.
        port: u16,
        /// Underlying failure.
        #[source]
        source: io::Error,
    },
}

/// A response decided by [`route`], independent of any socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// HTTP status code.
    pub status: u16,
    /// `Content-Type` header value.
    pub content_type: String,
    /// Response body.
    pub body: Vec<u8>,
    /// `Allow` header value, set on 405 responses.
    pub allow: Option<&'static str>,
    /// `Cache-Control` header value.
    pub cache_control: &'static str,
}

impl Reply {
    fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type: content_type.to_owned(),
            body,
            allow: None,
            cache_control: NO_STORE,
        }
    }

    fn error(status: u16, message: &str) -> Self {
        let body = serde_json::json!({ "error": message })
            .to_string()
            .into_bytes();
        Self::new(status, JSON, body)
    }
}

fn path_of(url: &str) -> &str {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    &url[..end]
}

/// Everything the routes need besides the state reader.
#[derive(Debug)]
pub struct App {
    /// Album art proxy.
    pub art: ArtProxy,
    /// Stored Jam link.
    pub jam: JamStore,
    /// Path of the Jam card page, read on every request.
    pub jam_html: PathBuf,
    /// Path of the heart rate card page, read on every request.
    pub heart_html: PathBuf,
    /// Path of the full-frame brand background page, read on every request.
    pub brand_html: PathBuf,
    /// Latest tempo estimate of the system audio.
    pub tempo: TempoHandle,
    /// Tempo range in which the cat dances.
    pub catjam_bpm: BpmRange,
    /// Latest heart rate reading.
    pub heart: HeartHandle,
    /// Path of the stock card page, read on every request.
    pub stock_html: PathBuf,
    /// Latest stock quotes.
    pub stocks: Stocks,
    /// Path of the steps card page, read on every request.
    pub steps_html: PathBuf,
    /// Latest Garmin step count.
    pub steps: StepsHandle,
}

impl App {
    /// The Jam link, treating an unreadable store as no link.
    fn jam_link(&self) -> Option<JamLink> {
        match self.jam.load() {
            Ok(link) => link,
            Err(err) => {
                tracing::warn!(error = %err, "reading the jam link failed");
                None
            }
        }
    }
}

fn page(path: &Path) -> Reply {
    match fs::read(path) {
        Ok(body) => Reply::new(200, HTML, body),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "reading html page failed");
            Reply::error(500, "page unavailable")
        }
    }
}

fn art_reply(app: &mut App, id: &str) -> Reply {
    let Some(id) = ArtId::parse(id) else {
        return Reply::error(404, "not found");
    };
    match app.art.fetch(&id) {
        Ok(Image {
            content_type,
            bytes,
        }) => {
            let mut reply = Reply::new(200, JSON, bytes);
            reply.content_type = content_type;
            reply.cache_control = ART_CACHE;
            reply
        }
        Err(err) => {
            tracing::warn!(error = %err, "fetching album art failed");
            Reply::error(502, "art unavailable")
        }
    }
}

/// Decide the response for a request without touching the outside world
/// beyond the art upstream and the files in `app`.
///
/// # Panics
///
/// Panics if the state cannot be serialized, which a plain struct of
/// strings, booleans and integers never does.
pub fn route(
    method: &Method,
    url: &str,
    read_state: impl FnOnce() -> MusicState,
    html_path: &Path,
    app: &mut App,
) -> Reply {
    let path = path_of(url);
    let art_id = path.strip_prefix("/art/");
    if !matches!(
        path,
        "/" | "/state.json" | "/jam" | "/jam.svg" | "/heart" | "/stock" | "/steps" | "/brand"
    ) && art_id.is_none()
    {
        return Reply::error(404, "not found");
    }
    if !matches!(method, Method::Get | Method::Head) {
        let mut reply = Reply::error(405, "method not allowed");
        reply.allow = Some("GET");
        return reply;
    }
    if let Some(id) = art_id {
        return art_reply(app, id);
    }
    match path {
        "/state.json" => {
            let mut state = read_state();
            state.jam = app.jam_link().map(|link| link.version());
            state.heart_rate = app.heart.get();
            state.stocks = app.stocks.get();
            state.steps = app.steps.get();
            let bpm = app.tempo.get();
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "bpm is a small positive estimate"
            )]
            {
                state.bpm = bpm.map(|b| b.round() as u16);
            }
            state.catjam =
                state.level != Level::Off && bpm.is_some_and(|b| app.catjam_bpm.contains(b));
            let body = serde_json::to_vec(&state).expect("state serializes to JSON");
            Reply::new(200, JSON, body)
        }
        "/jam.svg" => match app.jam_link() {
            Some(link) => Reply::new(200, SVG, link.qr_svg().into_bytes()),
            None => Reply::error(404, "no jam"),
        },
        "/jam" => page(&app.jam_html),
        "/heart" => page(&app.heart_html),
        "/brand" => page(&app.brand_html),
        "/stock" => page(&app.stock_html),
        "/steps" => page(&app.steps_html),
        _ => page(html_path),
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("header name and value are plain ASCII")
}

fn respond(request: Request, reply: Reply) -> io::Result<()> {
    let mut response = Response::from_data(reply.body)
        .with_status_code(StatusCode(reply.status))
        .with_header(header("Content-Type", &reply.content_type))
        .with_header(header("Cache-Control", reply.cache_control));
    if let Some(allow) = reply.allow {
        response = response.with_header(header("Allow", allow));
    }
    request.respond(response)
}

/// Bind the server to `127.0.0.1:port`; port 0 picks a free port.
///
/// # Errors
///
/// Returns [`ServerError::Bind`] when the port cannot be bound.
pub fn bind(port: u16) -> Result<Server, ServerError> {
    Server::http(("127.0.0.1", port)).map_err(|source| ServerError::Bind {
        port,
        source: io::Error::other(source),
    })
}

/// Serve requests until [`Server::unblock`] is called.
pub fn serve(
    server: &Server,
    read_state: impl Fn() -> MusicState,
    html_path: &Path,
    app: &mut App,
) {
    for request in server.incoming_requests() {
        let reply = route(request.method(), request.url(), &read_state, html_path, app);
        if let Err(err) = respond(request, reply) {
            tracing::warn!(error = %err, "sending response failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::thread;

    use serde_json::Value;

    use super::*;
    use crate::state::Level;
    use crate::steps::{Activity, Steps};
    use crate::stock::Quote;

    const STATE: MusicState = MusicState {
        playing: true,
        muted: false,
        volume: 68,
        level: Level::Mid,
        track: None,
        jam: None,
        bpm: None,
        catjam: false,
        heart_rate: None,
        stocks: Vec::new(),
        steps: None,
    };
    const PAGE: &[u8] = b"<html>hi</html>";
    const INDEX: &str = include_str!("../index.html");

    fn page() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.html");
        fs::write(&path, PAGE).unwrap();
        (dir, path)
    }

    fn app() -> App {
        App {
            art: ArtProxy::new("http://127.0.0.1:1/image/".to_owned()),
            jam: JamStore::new(PathBuf::from("/nonexistent/obs-music-overlay/jam")),
            jam_html: PathBuf::from("/nonexistent/jam.html"),
            heart_html: PathBuf::from("/nonexistent/heart.html"),
            brand_html: PathBuf::from("/nonexistent/brand.html"),
            stock_html: PathBuf::from("/nonexistent/stock.html"),
            steps_html: PathBuf::from("/nonexistent/steps.html"),
            tempo: TempoHandle::fixed(None),
            catjam_bpm: BpmRange::DEFAULT,
            heart: HeartHandle::fixed(None),
            stocks: Stocks::default(),
            steps: StepsHandle::fixed(None),
        }
    }

    fn get(url: &str, path: &Path) -> Reply {
        route(&Method::Get, url, || STATE, path, &mut app())
    }

    fn state_with(bpm: Option<f32>, state: MusicState) -> Value {
        let (_dir, path) = page();
        let mut app = app();
        app.tempo = TempoHandle::fixed(bpm);
        let reply = route(&Method::Get, "/state.json", || state, &path, &mut app);
        serde_json::from_slice(&reply.body).unwrap()
    }

    fn heart_state(bpm: Option<u16>) -> Value {
        let (_dir, path) = page();
        let mut app = app();
        app.heart = HeartHandle::fixed(bpm);
        let reply = route(&Method::Get, "/state.json", || STATE, &path, &mut app);
        serde_json::from_slice(&reply.body).unwrap()
    }

    #[test]
    fn heart_rate_in_state() {
        assert_eq!(heart_state(Some(86))["heart_rate"].as_u64(), Some(86));
    }

    #[test]
    fn heart_page_served() {
        let (dir, path) = page();
        let mut app = app_with("http://127.0.0.1:1/image/", dir.path());
        let reply = route(&Method::Get, "/heart", || STATE, &path, &mut app);
        assert_eq!(reply.status, 200);
        assert!(reply.content_type.starts_with("text/html"));
        assert_eq!(reply.body, b"<html>heart</html>");
    }

    #[test]
    fn brand_page_served() {
        let (dir, path) = page();
        let mut app = app_with("http://127.0.0.1:1/image/", dir.path());
        let reply = route(&Method::Get, "/brand", || STATE, &path, &mut app);
        assert_eq!(reply.status, 200);
        assert!(reply.content_type.starts_with("text/html"));
        assert_eq!(reply.body, b"<html>brand</html>");
    }

    #[test]
    fn stocks_empty() {
        let (_dir, path) = page();
        let reply = route(&Method::Get, "/state.json", || STATE, &path, &mut app());
        let v: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(v["stocks"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn stocks_in_state() {
        let (_dir, path) = page();
        let mut app = app();
        app.stocks = Stocks::fixed(vec![
            Some(Quote {
                symbol: "NVDA".to_owned(),
                price: 150.74,
                prev_close: 150.49,
            }),
            Some(Quote {
                symbol: "VERI".to_owned(),
                price: 3.0,
                prev_close: 3.0,
            }),
        ]);
        let reply = route(&Method::Get, "/state.json", || STATE, &path, &mut app);
        let v: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(v["stocks"][0]["symbol"], "NVDA");
        assert_eq!(v["stocks"][0]["price"], 150.74);
        assert_eq!(v["stocks"][0]["change_pct"], 0.17);
        assert_eq!(v["stocks"][1]["symbol"], "VERI");
    }

    #[test]
    fn steps_null() {
        let (_dir, path) = page();
        let reply = route(&Method::Get, "/state.json", || STATE, &path, &mut app());
        let v: Value = serde_json::from_slice(&reply.body).unwrap();
        assert!(v["steps"].is_null());
    }

    #[test]
    fn steps_in_state() {
        let (_dir, path) = page();
        let mut app = app();
        app.steps = StepsHandle::fixed(Some(Steps {
            steps: 8214,
            goal: 10000,
            activities: vec![Activity {
                kind: "running".into(),
                secs: 742,
                meters: 1621,
            }],
        }));
        let reply = route(&Method::Get, "/state.json", || STATE, &path, &mut app);
        let v: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(v["steps"]["steps"], 8214);
        assert_eq!(v["steps"]["goal"], 10000);
        assert_eq!(v["steps"]["activities"][0]["kind"], "running");
        assert_eq!(v["steps"]["activities"][0]["secs"], 742);
    }

    #[test]
    fn steps_page_served() {
        let (dir, path) = page();
        let mut app = app_with("http://127.0.0.1:1/image/", dir.path());
        let reply = route(&Method::Get, "/steps", || STATE, &path, &mut app);
        assert_eq!(reply.status, 200);
        assert!(reply.content_type.starts_with("text/html"));
        assert_eq!(reply.body, b"<html>steps</html>");
    }

    #[test]
    fn stock_page_served() {
        let (dir, path) = page();
        let mut app = app_with("http://127.0.0.1:1/image/", dir.path());
        let reply = route(&Method::Get, "/stock", || STATE, &path, &mut app);
        assert_eq!(reply.status, 200);
        assert!(reply.content_type.starts_with("text/html"));
        assert_eq!(reply.body, b"<html>stock</html>");
    }

    #[test]
    fn heart_rate_null() {
        assert!(heart_state(None)["heart_rate"].is_null());
    }

    #[test]
    fn catjam_in_range() {
        let v = state_with(Some(121.6), STATE);
        assert_eq!(
            (v["bpm"].as_u64(), v["catjam"].as_bool()),
            (Some(122), Some(true))
        );
    }

    #[test]
    fn catjam_out_of_range() {
        let v = state_with(Some(140.0), STATE);
        assert_eq!(
            (v["bpm"].as_u64(), v["catjam"].as_bool()),
            (Some(140), Some(false))
        );
    }

    #[test]
    fn catjam_off_when_silent() {
        let v = state_with(Some(120.0), MusicState::NO_MUSIC);
        assert_eq!(v["catjam"].as_bool(), Some(false));
    }

    #[test]
    fn bpm_null_when_unknown() {
        let v = state_with(None, STATE);
        assert!(v["bpm"].is_null());
        assert_eq!(v["catjam"].as_bool(), Some(false));
    }

    #[test]
    fn state_json() {
        let (_dir, path) = page();
        let reply = get("/state.json", &path);
        assert_eq!(reply.status, 200);
        assert!(reply.content_type.starts_with("application/json"));
        let body: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(body, serde_json::to_value(STATE).unwrap());
    }

    #[test]
    fn query_ignored() {
        let (_dir, path) = page();
        assert_eq!(get("/state.json?x=1", &path).status, 200);
        assert_eq!(get("/?x=1", &path).body, PAGE);
        assert_eq!(get("/#frag", &path).body, PAGE);
    }

    #[test]
    fn index() {
        let (_dir, path) = page();
        let reply = get("/", &path);
        assert_eq!(reply.status, 200);
        assert!(reply.content_type.starts_with("text/html"));
        assert_eq!(reply.body, PAGE);
    }

    #[test]
    fn html_read_per_request() {
        let (_dir, path) = page();
        fs::write(&path, b"new").unwrap();
        assert_eq!(get("/", &path).body, b"new");
    }

    #[test]
    fn unknown_404() {
        let (_dir, path) = page();
        for url in [
            "/etc/passwd",
            "/../index.html",
            "/index.html",
            "/state.json/",
            "/%2e%2e/x",
        ] {
            assert_eq!(get(url, &path).status, 404, "{url}");
        }
        let reply = route(&Method::Post, "/etc/passwd", || STATE, &path, &mut app());
        assert_eq!(reply.status, 404);
        assert_eq!(reply.body, br#"{"error":"not found"}"#);
    }

    #[test]
    fn post_405() {
        let (_dir, path) = page();
        let post = route(&Method::Post, "/state.json", || STATE, &path, &mut app());
        assert_eq!(post.status, 405);
        assert_eq!(post.allow, Some("GET"));
        assert_eq!(post.body, br#"{"error":"method not allowed"}"#);
        let put = route(&Method::Put, "/", || STATE, &path, &mut app());
        assert_eq!(put.status, 405);
        assert_eq!(put.allow, Some("GET"));
    }

    #[test]
    fn head_ok() {
        let (_dir, path) = page();
        assert_eq!(
            route(&Method::Head, "/", || STATE, &path, &mut app()).status,
            200
        );
        assert_eq!(
            route(&Method::Head, "/state.json", || STATE, &path, &mut app()).status,
            200
        );
    }

    #[test]
    fn page_unavailable_500() {
        let dir = tempfile::tempdir().unwrap();
        let reply = get("/", &dir.path().join("missing.html"));
        assert_eq!(reply.status, 500);
        assert!(reply.content_type.starts_with("application/json"));
        assert_eq!(reply.body, br#"{"error":"page unavailable"}"#);
    }

    #[test]
    fn binds_loopback() {
        let server = bind(0).unwrap();
        assert_eq!(
            server.server_addr().to_ip().unwrap().ip().to_string(),
            "127.0.0.1"
        );
    }

    #[test]
    fn end_to_end_sets_no_store() {
        let (_dir, path) = page();
        let server = bind(0).unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let mut app = app();
        thread::scope(|scope| {
            scope.spawn(|| serve(&server, || STATE, &path, &mut app));
            let mut stream = TcpStream::connect(addr).unwrap();
            stream
                .write_all(b"GET /state.json HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .unwrap();
            let mut text = String::new();
            stream.read_to_string(&mut text).unwrap();
            server.unblock();
            assert!(text.starts_with("HTTP/1.1 200"), "{text}");
            assert!(
                text.to_ascii_lowercase()
                    .contains("cache-control: no-store"),
                "{text}"
            );
            assert!(text.contains(r#""volume":68"#), "{text}");
        });
    }

    #[test]
    fn index_transparent_background() {
        let start = INDEX.find("html, body {").unwrap();
        let rule = &INDEX[start..start + INDEX[start..].find('}').unwrap()];
        assert!(rule.contains("background: transparent"));
    }

    #[test]
    fn index_polls_state_json() {
        assert!(INDEX.contains(r#"fetch("state.json""#));
        assert!(INDEX.contains(r#"cache: "no-store""#));
        let call = &INDEX[INDEX.find("setInterval(").unwrap()..];
        assert!(call[..call.find(';').unwrap()].contains("1000)"));
        assert!(!INDEX.contains(r#""/state.json""#));
    }

    #[test]
    fn index_messages_present() {
        for s in [
            "No music, I can hear you",
            "I can hear you",
            "speak up",
            "ping me in chat",
        ] {
            assert!(INDEX.contains(s), "{s}");
        }
    }

    #[test]
    fn index_no_external_urls() {
        assert!(!INDEX.contains("http://"));
        assert_eq!(INDEX.matches("https://").count(), 1);
        assert!(INDEX.contains("https://cdn.betterttv.net/emote/5f1b0186cf6d2144653d2970/2x"));
    }

    #[test]
    fn index_text_set_via_text_content() {
        assert!(!INDEX.contains("innerHTML"));
        assert!(INDEX.contains("textContent"));
    }

    #[test]
    fn index_colour_tokens() {
        for token in ["@ok@", "@warn@", "@bad@", "@bg@", "@fg@"] {
            assert_eq!(INDEX.matches(token).count(), 1, "{token}");
        }
        assert!(INDEX.contains("--ok:@ok@; --warn:@warn@; --bad:@bad@; --bg:@bg@; --fg:@fg@;"));
    }

    fn style() -> &'static str {
        let start = INDEX.find("<style>").unwrap();
        &INDEX[start..INDEX.find("</style>").unwrap()]
    }

    #[test]
    fn animations_respect_reduced_motion() {
        assert!(INDEX.contains("prefers-reduced-motion"));
    }

    #[test]
    fn has_keyframes() {
        assert!(INDEX.contains("@keyframes"));
    }

    #[test]
    fn off_is_still() {
        let start = INDEX.find("#pill.off .eq span").unwrap();
        let rule = &INDEX[start..start + INDEX[start..].find('}').unwrap()];
        assert!(rule.contains("animation: none"));
    }

    #[test]
    fn no_colour_literals_in_css() {
        let css = style();
        let hex = css
            .match_indices('#')
            .any(|(i, _)| css[i + 1..].starts_with(|c: char| c.is_ascii_hexdigit()));
        assert!(!hex);
        assert!(!css.contains("rgb(") && !css.contains("rgba("));
    }

    #[test]
    fn faces_cover_every_level() {
        for face in [
            "(＾▽＾)ノ",
            "(・ω・)ノ",
            "( ˘▽˘)っ",
            "(◕‿◕)",
            "♪(´ε｀ )",
            "(￣▽￣)ノ♪",
            "ヾ(＾∇＾)",
            "(◕‿◕)♪",
            "(・_・;)",
            "(°ロ°) !",
            "(⊙_⊙;)",
            "(；￣Д￣)",
            "(╯°□°)╯",
            "ヽ(°〇°)ﾉ",
            "(ノ°益°)ノ",
            "(⊙△⊙)!!",
        ] {
            assert!(INDEX.contains(face), "{face}");
        }
    }

    #[test]
    fn faces_avoid_fallback_scripts() {
        for c in ["ಠ", "٩", "۶"] {
            assert!(!INDEX.contains(c), "{c}");
        }
    }

    #[test]
    fn face_font_stack() {
        assert!(INDEX.contains(r#""Noto Sans CJK JP""#));
    }

    #[test]
    fn level_property_registered() {
        assert!(INDEX.contains("@property --level"));
    }

    #[test]
    fn stale_pause_beats_animation_shorthands() {
        let start = INDEX.find("#pill.stale, #pill.stale *").unwrap();
        let rule = &INDEX[start..start + INDEX[start..].find('}').unwrap()];
        assert!(rule.contains("animation-play-state: paused !important"));
    }

    #[test]
    fn face_rotation_uses_one_restartable_timer() {
        assert_eq!(INDEX.matches("8000").count(), 1);
        assert!(INDEX.contains("clearTimeout(faceTimer)"));
        assert!(INDEX.contains("clearTimeout(fadeTimers.get(el))"));
    }

    #[test]
    fn out_of_order_polls_are_dropped() {
        assert!(INDEX.contains("if (id < applied) return;"));
    }

    // --- Jam and art routes ---

    const ID: &str = "ab67616d0000b27339318421968d1eaf707c5376";

    fn app_with(base: &str, dir: &Path) -> App {
        let jam_html = dir.join("jam.html");
        fs::write(&jam_html, b"<html>jam</html>").unwrap();
        let heart_html = dir.join("heart.html");
        fs::write(&heart_html, b"<html>heart</html>").unwrap();
        let brand_html = dir.join("brand.html");
        fs::write(&brand_html, b"<html>brand</html>").unwrap();
        let stock_html = dir.join("stock.html");
        fs::write(&stock_html, b"<html>stock</html>").unwrap();
        let steps_html = dir.join("steps.html");
        fs::write(&steps_html, b"<html>steps</html>").unwrap();
        App {
            art: ArtProxy::new(base.to_owned()),
            jam: JamStore::new(dir.join("jam")),
            jam_html,
            heart_html,
            brand_html,
            stock_html,
            steps_html,
            tempo: TempoHandle::fixed(None),
            catjam_bpm: BpmRange::DEFAULT,
            heart: HeartHandle::fixed(None),
            stocks: Stocks::default(),
            steps: StepsHandle::fixed(None),
        }
    }

    fn fake_upstream(status: u16, content_type: &'static str) -> String {
        let server = Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/image/", server.server_addr().to_ip().unwrap());
        thread::spawn(move || {
            for request in server.incoming_requests() {
                let header = Header::from_bytes("Content-Type", content_type).unwrap();
                let response = Response::from_data(b"img".to_vec())
                    .with_status_code(status)
                    .with_header(header);
                let _ = request.respond(response);
            }
        });
        base
    }

    #[test]
    fn art_bad_id_404() {
        let (_dir, path) = page();
        for url in [
            "/art/",
            "/art/abc",
            "/art/AB67616D0000B27339318421968D1EAF707C5376",
            "/art/ab67616d0000b27339318421968d1eaf707c5376/x",
            "/art/../state.json",
        ] {
            assert_eq!(get(url, &path).status, 404, "{url}");
        }
    }

    #[test]
    fn art_upstream_failure_502() {
        let (dir, path) = page();
        let mut app = app_with(&fake_upstream(500, "image/png"), dir.path());
        let reply = route(
            &Method::Get,
            &format!("/art/{ID}"),
            || STATE,
            &path,
            &mut app,
        );
        assert_eq!(reply.status, 502);
        assert_eq!(reply.body, br#"{"error":"art unavailable"}"#);
        let mut app = app_with(&fake_upstream(200, "text/html"), dir.path());
        let reply = route(
            &Method::Get,
            &format!("/art/{ID}"),
            || STATE,
            &path,
            &mut app,
        );
        assert_eq!(reply.status, 502);
    }

    #[test]
    fn art_success_headers() {
        let (dir, path) = page();
        let mut app = app_with(&fake_upstream(200, "image/jpeg"), dir.path());
        let reply = route(
            &Method::Get,
            &format!("/art/{ID}?x=1"),
            || STATE,
            &path,
            &mut app,
        );
        assert_eq!(reply.status, 200);
        assert_eq!(reply.content_type, "image/jpeg");
        assert_eq!(reply.cache_control, "max-age=86400");
        assert_eq!(reply.body, b"img");
        let post = route(
            &Method::Post,
            &format!("/art/{ID}"),
            || STATE,
            &path,
            &mut app,
        );
        assert_eq!(post.status, 405);
    }

    #[test]
    fn jam_svg_follows_store() {
        let (dir, path) = page();
        let mut app = app_with("http://127.0.0.1:1/image/", dir.path());
        let reply = route(&Method::Get, "/jam.svg", || STATE, &path, &mut app);
        assert_eq!(reply.status, 404);
        assert_eq!(reply.body, br#"{"error":"no jam"}"#);
        let link = JamLink::parse("https://spotify.link/abc").unwrap();
        app.jam.save(&link).unwrap();
        let reply = route(&Method::Get, "/jam.svg", || STATE, &path, &mut app);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.content_type, "image/svg+xml");
        assert_eq!(reply.cache_control, "no-store");
        let state = route(&Method::Get, "/state.json", || STATE, &path, &mut app);
        let body: Value = serde_json::from_slice(&state.body).unwrap();
        assert_eq!(body["jam"], link.version());
    }

    #[test]
    fn broken_jam_file_is_no_jam() {
        let (dir, path) = page();
        let app = &mut app_with("http://127.0.0.1:1/image/", dir.path());
        fs::write(app.jam.path(), "junk").unwrap();
        assert_eq!(
            route(&Method::Get, "/jam.svg", || STATE, &path, app).status,
            404
        );
    }

    #[test]
    fn jam_page_served_fresh() {
        let (dir, path) = page();
        let mut app = app_with("http://127.0.0.1:1/image/", dir.path());
        let reply = route(&Method::Get, "/jam", || STATE, &path, &mut app);
        assert_eq!(reply.status, 200);
        assert!(reply.content_type.starts_with("text/html"));
        assert_eq!(reply.body, b"<html>jam</html>");
        fs::write(&app.jam_html, b"new").unwrap();
        assert_eq!(
            route(&Method::Head, "/jam", || STATE, &path, &mut app).body,
            b"new"
        );
        assert_eq!(
            route(&Method::Post, "/jam", || STATE, &path, &mut app).status,
            405
        );
    }
}
