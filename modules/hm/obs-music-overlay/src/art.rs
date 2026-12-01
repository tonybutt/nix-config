//! Album art proxy with a one-image cache.

use std::io::{self, Read};
use std::time::Duration;

use reqwest::blocking::Client;
use thiserror::Error;

use crate::track::ArtId;

/// The real image host.
pub const SPOTIFY_IMAGES: &str = "https://i.scdn.co/image/";
const TIMEOUT: Duration = Duration::from_secs(3);
const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// Failure to fetch an image.
#[derive(Debug, Error)]
pub enum ArtError {
    /// The request failed or timed out.
    #[error("requesting the image")]
    Request(#[source] reqwest::Error),
    /// The upstream answered with a non-success status.
    #[error("upstream answered {0}")]
    Status(u16),
    /// The upstream content type is not `image/*`.
    #[error("upstream content type {0:?} is not an image")]
    NotImage(String),
    /// The body is larger than 2 MB.
    #[error("image is larger than {MAX_BYTES} bytes")]
    TooLarge,
    /// Reading the body failed.
    #[error("reading the image body")]
    Read(#[source] io::Error),
}

/// A fetched image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Upstream `Content-Type`, always starting with `image/`.
    pub content_type: String,
    /// Image bytes.
    pub bytes: Vec<u8>,
}

/// Fetches images from a base URL, remembering only the last one.
#[derive(Debug)]
pub struct ArtProxy {
    base_url: String,
    client: Client,
    last: Option<(ArtId, Image)>,
}

impl ArtProxy {
    /// Proxy images found under `base_url` (which ends in `/`).
    ///
    /// # Panics
    ///
    /// Panics if the TLS backend cannot initialize.
    #[must_use]
    pub fn new(base_url: String) -> Self {
        let client = Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("the TLS backend initializes");
        Self {
            base_url,
            client,
            last: None,
        }
    }

    /// Fetch the image, from the cache when it is the last one served.
    ///
    /// # Errors
    ///
    /// Returns [`ArtError`] on a failed request, a non-success status, a
    /// non-image content type or a body over 2 MB.
    pub fn fetch(&mut self, id: &ArtId) -> Result<Image, ArtError> {
        if let Some((cached, image)) = &self.last
            && cached == id
        {
            return Ok(image.clone());
        }
        let image = self.download(id)?;
        self.last = Some((id.clone(), image.clone()));
        Ok(image)
    }

    fn download(&self, id: &ArtId) -> Result<Image, ArtError> {
        let url = format!("{}{}", self.base_url, id.as_str());
        let response = self.client.get(url).send().map_err(ArtError::Request)?;
        if !response.status().is_success() {
            return Err(ArtError::Status(response.status().as_u16()));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        if !content_type.to_ascii_lowercase().starts_with("image/") {
            return Err(ArtError::NotImage(content_type));
        }
        let mut bytes = Vec::new();
        response
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(ArtError::Read)?;
        if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_BYTES) {
            return Err(ArtError::TooLarge);
        }
        Ok(Image {
            content_type,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use tiny_http::{Header, Response, Server};

    use super::*;

    const ID: &str = "ab67616d0000b27339318421968d1eaf707c5376";

    /// Fake upstream answering every request with the given response.
    fn run_fake(
        status: u16,
        content_type: &'static str,
        body: Vec<u8>,
        hits: &'static AtomicUsize,
    ) -> String {
        let server = Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/image/", server.server_addr().to_ip().unwrap());
        thread::spawn(move || {
            for request in server.incoming_requests() {
                hits.fetch_add(1, Ordering::SeqCst);
                let header = Header::from_bytes("Content-Type", content_type).unwrap();
                let response = Response::from_data(body.clone())
                    .with_status_code(status)
                    .with_header(header);
                let _ = request.respond(response);
            }
        });
        base
    }

    fn id() -> ArtId {
        ArtId::parse(ID).unwrap()
    }

    #[test]
    fn success_then_cache_hit() {
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let mut proxy = ArtProxy::new(run_fake(200, "image/jpeg", b"jpegdata".to_vec(), &HITS));
        let first = proxy.fetch(&id()).unwrap();
        assert_eq!(first.content_type, "image/jpeg");
        assert_eq!(first.bytes, b"jpegdata");
        assert_eq!(proxy.fetch(&id()).unwrap(), first);
        assert_eq!(HITS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn non_image_rejected() {
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let mut proxy = ArtProxy::new(run_fake(200, "text/html", b"<html>".to_vec(), &HITS));
        assert!(matches!(proxy.fetch(&id()), Err(ArtError::NotImage(_))));
    }

    #[test]
    fn redirect_not_followed() {
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let mut proxy = ArtProxy::new(run_fake(302, "image/png", b"no".to_vec(), &HITS));
        assert!(matches!(proxy.fetch(&id()), Err(ArtError::Status(302))));
    }

    #[test]
    fn upstream_404_rejected() {
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let mut proxy = ArtProxy::new(run_fake(404, "image/png", b"no".to_vec(), &HITS));
        assert!(matches!(proxy.fetch(&id()), Err(ArtError::Status(404))));
    }

    #[test]
    fn oversize_rejected() {
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let big = vec![0u8; usize::try_from(MAX_BYTES).unwrap() + 1];
        let mut proxy = ArtProxy::new(run_fake(200, "image/jpeg", big, &HITS));
        assert!(matches!(proxy.fetch(&id()), Err(ArtError::TooLarge)));
    }

    #[test]
    fn failure_is_not_cached() {
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let mut proxy = ArtProxy::new(run_fake(404, "image/png", b"no".to_vec(), &HITS));
        let _ = proxy.fetch(&id());
        let _ = proxy.fetch(&id());
        assert_eq!(HITS.load(Ordering::SeqCst), 2);
    }
}
