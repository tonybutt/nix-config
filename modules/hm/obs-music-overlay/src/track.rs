//! Current track metadata read from MPRIS.

use serde::{Serialize, Serializer};
use serde_json::Value;

const ART_PREFIX: &str = "https://i.scdn.co/image/";
const ART_ID_LEN: usize = 40;

/// Identifier of an album image: 40 lowercase hex characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtId(String);

impl Serialize for ArtId {
    /// Serializes as the relative path `art/<id>` the pages request.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("art/{}", self.0))
    }
}

impl ArtId {
    /// Accept `text` only when it is exactly 40 lowercase hex characters.
    #[must_use]
    pub fn parse(text: &str) -> Option<ArtId> {
        let valid = text.len() == ART_ID_LEN
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        valid.then(|| ArtId(text.to_owned()))
    }

    /// The identifier text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What is playing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Track {
    /// Track title, never empty.
    pub title: String,
    /// Artists joined with ", ", or empty when unknown.
    pub artist: String,
    /// Album image, serialized as the relative path `art/<id>`.
    pub art: Option<ArtId>,
}

/// Parse `busctl --user --json=short get-property ... Metadata` output.
///
/// Returns `None` when the output is not that shape or has no title.
#[must_use]
pub fn parse_metadata(json: &str) -> Option<Track> {
    let root: Value = serde_json::from_str(json).ok()?;
    let data = root.get("data")?;
    let field = |key: &str| data.get(key)?.get("data");
    let title = field("xesam:title")?.as_str().filter(|t| !t.is_empty())?;
    let artist = field("xesam:artist")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let art = field("mpris:artUrl")
        .and_then(Value::as_str)
        .and_then(|url| url.strip_prefix(ART_PREFIX))
        .and_then(ArtId::parse);
    Some(Track {
        title: title.to_owned(),
        artist,
        art,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const METADATA: &str = include_str!("../fixtures/metadata.json");
    const ID: &str = "ab67616d0000b27339318421968d1eaf707c5376";

    fn with(key: &str, ty: &str, data: &Value) -> String {
        let mut v: Value = serde_json::from_str(METADATA).unwrap();
        v["data"][key] = json!({"type": ty, "data": data});
        v.to_string()
    }

    #[test]
    fn parses_fixture() {
        let track = parse_metadata(METADATA).unwrap();
        assert_eq!(track.title, "Jaka Jaan");
        assert_eq!(track.artist, "Zedd");
        assert_eq!(track.art, ArtId::parse(ID));
        assert_eq!(
            serde_json::to_value(&track).unwrap(),
            json!({"title": "Jaka Jaan", "artist": "Zedd", "art": format!("art/{ID}")})
        );
    }

    #[test]
    fn artists_joined() {
        let text = with("xesam:artist", "as", &json!(["A", "B"]));
        assert_eq!(parse_metadata(&text).unwrap().artist, "A, B");
        let text = with("xesam:artist", "as", &json!([]));
        assert_eq!(parse_metadata(&text).unwrap().artist, "");
    }

    #[test]
    fn missing_artist_is_empty() {
        let mut v: Value = serde_json::from_str(METADATA).unwrap();
        v["data"].as_object_mut().unwrap().remove("xesam:artist");
        assert_eq!(parse_metadata(&v.to_string()).unwrap().artist, "");
    }

    #[test]
    fn no_title_is_none() {
        assert_eq!(parse_metadata(&with("xesam:title", "s", &json!(""))), None);
        let mut v: Value = serde_json::from_str(METADATA).unwrap();
        v["data"].as_object_mut().unwrap().remove("xesam:title");
        assert_eq!(parse_metadata(&v.to_string()), None);
    }

    #[test]
    fn foreign_art_urls_dropped() {
        for url in [
            "http://i.scdn.co/image/ab67616d0000b27339318421968d1eaf707c5376",
            "https://evil.example/image/ab67616d0000b27339318421968d1eaf707c5376",
            "https://i.scdn.co/image/AB67616D0000B27339318421968D1EAF707C5376",
            "https://i.scdn.co/image/abc",
            "https://i.scdn.co/image/ab67616d0000b27339318421968d1eaf707c5376/x",
        ] {
            let track = parse_metadata(&with("mpris:artUrl", "s", &json!(url))).unwrap();
            assert_eq!(track.art, None, "{url}");
            assert_eq!(serde_json::to_value(&track).unwrap()["art"], Value::Null);
        }
    }

    #[test]
    fn garbage_is_none() {
        assert_eq!(parse_metadata("not json"), None);
        assert_eq!(parse_metadata("{}"), None);
        assert_eq!(parse_metadata(r#"{"data":5}"#), None);
    }

    #[test]
    fn art_id_validation() {
        assert!(ArtId::parse(ID).is_some());
        assert!(ArtId::parse(&ID[1..]).is_none());
        assert!(ArtId::parse(&ID.to_uppercase()).is_none());
        assert!(ArtId::parse(&format!("{}g", &ID[1..])).is_none());
    }
}
