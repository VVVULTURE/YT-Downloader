//! Validation of what the user typed.

use crate::{Error, ErrorKind};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Url(String),
    Search(String),
}

/// Hosts accepted when only YouTube is allowed (the hosted web app, so it
/// can't be used to make requests to arbitrary or internal addresses).
const YOUTUBE_HOSTS: [&str; 6] =
    ["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com", "youtu.be", "www.youtube-nocookie.com"];

/// Decides whether the link box holds a URL or free search text.
pub fn parse_link(link: &str, youtube_only: bool) -> Result<Target, Error> {
    let link = link.trim();
    let invalid = |msg: &str| Error::new(ErrorKind::InvalidInput, msg);
    if link.len() > 2048 || link.chars().any(char::is_control) {
        return Err(invalid("That link or search text is not usable."));
    }
    let lower = link.to_ascii_lowercase();
    let has_scheme = lower.contains("://");
    let looks_like_host = !link.contains(char::is_whitespace)
        && (YOUTUBE_HOSTS.iter().any(|h| lower.starts_with(&format!("{h}/"))) || lower.starts_with("www."));
    if !has_scheme && !looks_like_host {
        return if link.is_empty() {
            Err(invalid("Please provide a URL or search terms."))
        } else {
            Ok(Target::Search(link.into()))
        };
    }

    let full = if has_scheme { link.to_string() } else { format!("https://{link}") };
    let url = Url::parse(&full).map_err(|_| invalid("That doesn't look like a valid link."))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("Only http and https links are supported."));
    }
    if youtube_only && !url.host_str().is_some_and(|h| YOUTUBE_HOSTS.contains(&h)) {
        return Err(invalid(
            "That doesn't look like a YouTube link. Paste a full video URL, or use the search fields.",
        ));
    }
    Ok(Target::Url(url.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_search_text() {
        assert_eq!(parse_link(" https://youtu.be/abc ", true).unwrap(), Target::Url("https://youtu.be/abc".into()));
        assert_eq!(
            parse_link("youtube.com/watch?v=abc", true).unwrap(),
            Target::Url("https://youtube.com/watch?v=abc".into())
        );
        assert_eq!(parse_link("Adele Hello", true).unwrap(), Target::Search("Adele Hello".into()));
        // Anything that could be read as a command line option stays search text.
        assert_eq!(parse_link("--exec=rm", true).unwrap(), Target::Search("--exec=rm".into()));
    }

    #[test]
    fn rejects_unsafe_or_foreign_links() {
        for bad in ["", "file:///etc/passwd", "ftp://youtube.com/x", "a\nb"] {
            assert!(parse_link(bad, false).is_err(), "{bad:?}");
        }
        for foreign in ["http://127.0.0.1/admin", "https://youtube.com.evil.test/x", "https://user@evil.test/"] {
            assert!(parse_link(foreign, true).is_err(), "{foreign:?}");
        }
        assert!(parse_link("https://vimeo.com/1", false).is_ok());
    }
}
