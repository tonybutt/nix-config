//! Poll a stock quote from Yahoo's chart endpoint.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use serde::Serialize;
use serde::ser::SerializeStruct;
use serde_json::Value;

/// The real quote host; the symbol is appended.
pub const YAHOO: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";
const POLL_EVERY: Duration = Duration::from_secs(30);
const HOLD_LAST: Duration = Duration::from_mins(15);
const TIMEOUT: Duration = Duration::from_secs(5);

/// A price quote.
#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    /// Ticker symbol.
    pub symbol: String,
    /// Latest price.
    pub price: f64,
    /// Previous close.
    pub prev_close: f64,
}

impl Quote {
    /// Percent change from the previous close, rounded to 2 decimals; 0 when unknown.
    #[must_use]
    pub fn change_pct(&self) -> f64 {
        if !(self.prev_close.is_finite() && self.prev_close > 0.0 && self.price.is_finite()) {
            return 0.0;
        }
        ((self.price - self.prev_close) / self.prev_close * 10_000.0).round() / 100.0
    }
}

impl Serialize for Quote {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Quote", 4)?;
        st.serialize_field("symbol", &self.symbol)?;
        st.serialize_field("price", &self.price)?;
        st.serialize_field("prev_close", &self.prev_close)?;
        st.serialize_field("change_pct", &self.change_pct())?;
        st.end()
    }
}

/// Extract a [`Quote`] from a Yahoo chart response.
#[must_use]
pub fn parse_chart(json: &str) -> Option<Quote> {
    let v: Value = serde_json::from_str(json).ok()?;
    let meta = v.get("chart")?.get("result")?.get(0)?.get("meta")?;
    let symbol = meta.get("symbol")?.as_str()?.to_owned();
    let price = meta.get("regularMarketPrice")?.as_f64()?;
    let prev_close = meta.get("chartPreviousClose")?.as_f64()?;
    if !price.is_finite() || price <= 0.0 || !prev_close.is_finite() {
        return None;
    }
    Some(Quote {
        symbol,
        price,
        prev_close,
    })
}

/// Shared, cheaply cloneable latest quote.
#[derive(Debug, Clone, Default)]
pub struct StockHandle(Arc<Mutex<Option<Quote>>>);

impl StockHandle {
    /// A handle that reports `quote` (for tests and wiring).
    #[must_use]
    pub fn fixed(quote: Option<Quote>) -> StockHandle {
        StockHandle(Arc::new(Mutex::new(quote)))
    }

    /// The latest quote, `None` when unknown.
    #[must_use]
    pub fn get(&self) -> Option<Quote> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, quote: Option<Quote>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = quote;
    }
}

fn fetch(client: &Client, url: &str) -> Result<Quote, String> {
    let resp = client.get(url).send().map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("status {}", resp.status()));
    }
    let body = resp.text().map_err(|e| e.to_string())?;
    parse_chart(&body).ok_or_else(|| "unrecognised response".to_owned())
}

/// Start polling `symbol` under `base_url` (which ends in `/`).
#[must_use]
pub fn spawn(symbol: String, base_url: String) -> StockHandle {
    spawn_with(symbol, base_url, POLL_EVERY, HOLD_LAST)
}

fn spawn_with(symbol: String, base_url: String, every: Duration, hold: Duration) -> StockHandle {
    let handle = StockHandle::default();
    let shared = handle.clone();
    let started = thread::Builder::new()
        .name("stock-poller".into())
        .spawn(move || {
            let client = match Client::builder()
                .timeout(TIMEOUT)
                .user_agent("obsctl")
                .build()
            {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!(error = %e, "stock client unavailable");
                    return;
                }
            };
            let url = format!("{base_url}{symbol}?interval=1d&range=1d");
            let mut last_ok: Option<Instant> = None;
            loop {
                match fetch(&client, &url) {
                    Ok(q) => {
                        shared.set(Some(q));
                        last_ok = Some(Instant::now());
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, symbol = %symbol, "stock fetch failed");
                        if last_ok.is_none_or(|t| t.elapsed() > hold) {
                            shared.set(None);
                        }
                    }
                }
                thread::sleep(every);
            }
        });
    if let Err(e) = started {
        tracing::warn!(error = %e, "could not start stock thread");
    }
    handle
}

/// Latest quotes for several symbols, in config order.
#[derive(Debug, Clone, Default)]
pub struct Stocks(Vec<StockHandle>);

impl Stocks {
    /// Start one poller per symbol under `base_url`.
    #[must_use]
    pub fn spawn(symbols: &[String], base_url: &str) -> Stocks {
        Stocks(
            symbols
                .iter()
                .map(|s| spawn(s.clone(), base_url.to_owned()))
                .collect(),
        )
    }

    /// Fixed quotes, one per handle (for tests and wiring).
    #[must_use]
    pub fn fixed(quotes: Vec<Option<Quote>>) -> Stocks {
        Stocks(quotes.into_iter().map(StockHandle::fixed).collect())
    }

    /// Known quotes, in config order.
    #[must_use]
    pub fn get(&self) -> Vec<Quote> {
        self.0.iter().filter_map(StockHandle::get).collect()
    }
}

/// Validate a ticker symbol; it is interpolated into the quote URL.
///
/// # Errors
/// When empty, over 15 chars, or containing anything but ASCII alphanumerics and `. - ^ =`.
pub fn parse_symbol(s: &str) -> Result<String, String> {
    let ok = (1..=15).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '^' | '='));
    if ok {
        Ok(s.to_owned())
    } else {
        Err(format!("invalid ticker symbol {s:?}"))
    }
}

/// Reject duplicate symbols.
///
/// # Errors
/// Names the first duplicate.
pub fn unique_symbols(symbols: &[String]) -> Result<(), String> {
    for (i, s) in symbols.iter().enumerate() {
        if symbols[..i].contains(s) {
            return Err(format!("duplicate stock symbol {s}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const FIX: &str = include_str!("../fixtures/yahoo_nvda.json");

    #[test]
    fn parses_fixture() {
        let q = parse_chart(FIX).unwrap();
        assert_eq!(q.symbol, "NVDA");
        assert!((q.price - 150.74).abs() < 1e-9);
        assert!((q.prev_close - 150.49).abs() < 1e-9);
    }
    #[test]
    fn parse_rejects_garbage() {
        assert_eq!(parse_chart("{}"), None);
        assert_eq!(parse_chart("not json"), None);
        assert_eq!(
            parse_chart(r#"{"chart":{"result":[{"meta":{"symbol":"NVDA"}}]}}"#),
            None
        );
    }
    #[test]
    fn parse_rejects_non_finite() {
        let bad = |p: &str| {
            format!(
                r#"{{"chart":{{"result":[{{"meta":{{"symbol":"X","regularMarketPrice":{p},"chartPreviousClose":1.0}}}}]}}}}"#
            )
        };
        assert_eq!(parse_chart(&bad("NaN")), None);
        assert_eq!(parse_chart(&bad("null")), None);
        assert_eq!(parse_chart(&bad("0")), None);
        assert_eq!(parse_chart(&bad("-3")), None);
    }
    #[test]
    fn change_pct_rounds() {
        let q = Quote {
            symbol: "NVDA".into(),
            price: 150.74,
            prev_close: 150.49,
        };
        assert!((q.change_pct() - 0.17).abs() < 1e-9);
        let z = Quote {
            symbol: "X".into(),
            price: 100.0,
            prev_close: 0.0,
        };
        assert!(z.change_pct().abs() < 1e-9);
    }
    #[test]
    fn serializes_change_pct() {
        let q = Quote {
            symbol: "NVDA".into(),
            price: 150.74,
            prev_close: 150.49,
        };
        let v = serde_json::to_value(&q).unwrap();
        assert_eq!(v["change_pct"], 0.17);
        assert_eq!(v["symbol"], "NVDA");
    }
    #[test]
    fn poll_every_is_30s() {
        assert_eq!(POLL_EVERY, Duration::from_secs(30));
    }
    #[test]
    fn fixed_handle() {
        assert_eq!(StockHandle::fixed(None).get(), None);
        let q = parse_chart(FIX);
        assert_eq!(StockHandle::fixed(q.clone()).get(), q);
    }

    fn q(sym: &str) -> Quote {
        Quote {
            symbol: sym.into(),
            price: 1.0,
            prev_close: 1.0,
        }
    }

    #[test]
    fn stocks_keep_config_order() {
        let s = Stocks::fixed(vec![Some(q("NVDA")), Some(q("VERI"))]);
        let syms: Vec<String> = s.get().into_iter().map(|q| q.symbol).collect();
        assert_eq!(syms, ["NVDA", "VERI"]);
    }
    #[test]
    fn stocks_skip_unknown() {
        let s = Stocks::fixed(vec![None, Some(q("VERI")), None]);
        assert_eq!(s.get(), vec![q("VERI")]);
        assert_eq!(Stocks::fixed(vec![]).get().len(), 0);
        assert_eq!(Stocks::default().get().len(), 0);
    }
    #[test]
    fn symbol_accepts_tickers() {
        for s in ["NVDA", "VERI", "BRK-B", "BRK.B", "^GSPC", "EURUSD=X", "7203.T"] {
            assert_eq!(parse_symbol(s), Ok(s.to_owned()), "{s}");
        }
    }
    #[test]
    fn symbol_rejects_url_breakers() {
        for s in ["", " NVDA", "NV/DA", "NVDA?x=1", "NV DA", "a#b", "VERYLONGSYMBOLNAME1"] {
            assert!(parse_symbol(s).is_err(), "{s:?}");
        }
    }
    #[test]
    fn symbols_reject_duplicates() {
        let v = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(unique_symbols(&v(&["NVDA", "VERI"])).is_ok());
        assert!(unique_symbols(&v(&["NVDA", "VERI", "NVDA"])).is_err());
    }

    /// Serve the fixture for the first `ok_count` requests, then 500s.
    fn server(ok_count: usize) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", server.server_addr().to_ip().unwrap());
        let hits = AtomicUsize::new(0);
        thread::spawn(move || {
            for req in server.incoming_requests() {
                let resp = if hits.fetch_add(1, Ordering::SeqCst) < ok_count {
                    tiny_http::Response::from_string(FIX).with_status_code(200)
                } else {
                    tiny_http::Response::from_string("boom").with_status_code(500)
                };
                let _ = req.respond(resp);
            }
        });
        base
    }

    fn wait_for(h: &StockHandle, ok: impl Fn(Option<Quote>) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if ok(h.get()) {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn spawn_fetches_from_server() {
        let h = spawn_with(
            "NVDA".into(),
            server(usize::MAX),
            Duration::from_millis(50),
            Duration::from_secs(60),
        );
        assert!(wait_for(&h, |q| q.is_some_and(|q| (q.price - 150.74).abs() < 1e-9)));
    }

    #[test]
    fn spawn_keeps_last_on_error() {
        let h = spawn_with(
            "NVDA".into(),
            server(1),
            Duration::from_millis(50),
            Duration::from_secs(60),
        );
        assert!(wait_for(&h, |q| q.is_some()));
        thread::sleep(Duration::from_millis(400));
        assert!(h.get().is_some());
    }

    #[test]
    fn spawn_drops_after_hold() {
        let h = spawn_with(
            "NVDA".into(),
            server(1),
            Duration::from_millis(50),
            Duration::from_millis(150),
        );
        assert!(wait_for(&h, |q| q.is_some()));
        assert!(wait_for(&h, |q| q.is_none()));
    }
}
