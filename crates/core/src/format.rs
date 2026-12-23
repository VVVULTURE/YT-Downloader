//! yt-dlp format selection strings.

/// `-f` value for a video download. `max_height` is a ceiling; a video whose
/// best is lower still downloads. Whether nothing at all fits under it is
/// decided beforehand from the probed formats, so ending in an uncapped
/// catch-all is safe.
pub fn video_format(max_height: Option<u16>, max_mbps: Option<u16>) -> String {
    let h = max_height.map(|h| format!("[height<={h}]")).unwrap_or_default();
    let mut clauses = Vec::new();
    if let Some(mbps) = max_mbps {
        let kbps = u32::from(mbps) * 1000; // yt-dlp's vbr/tbr are in kbit/s
        clauses.push(format!("bestvideo{h}[vbr<={kbps}]+bestaudio"));
        clauses.push(format!("bestvideo{h}[tbr<={kbps}]+bestaudio"));
        clauses.push(format!("best{h}[tbr<={kbps}]"));
    }
    clauses.push(format!("bestvideo{h}+bestaudio"));
    clauses.push(format!("best{h}"));
    if max_height.is_some() {
        clauses.push("bestvideo+bestaudio".into());
        clauses.push("best".into());
    }
    clauses.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_without_caps() {
        assert_eq!(video_format(None, None), "bestvideo+bestaudio/best");
    }

    #[test]
    fn height_and_bitrate_caps() {
        assert_eq!(
            video_format(Some(720), Some(4)),
            "bestvideo[height<=720][vbr<=4000]+bestaudio/bestvideo[height<=720][tbr<=4000]+bestaudio/\
             best[height<=720][tbr<=4000]/bestvideo[height<=720]+bestaudio/best[height<=720]/\
             bestvideo+bestaudio/best"
        );
    }
}
