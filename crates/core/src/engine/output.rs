//! The line protocol asked of yt-dlp with `--progress-template` and `--print`.

use crate::protocol::Event;
use std::path::PathBuf;

pub(super) const DOWNLOAD_TEMPLATE: &str = "download:@@P|%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(info.playlist_index)s|%(info.n_entries)s";
pub(super) const POSTPROCESS_TEMPLATE: &str = "postprocess:@@C|%(progress.status)s|%(progress.postprocessor)s";
pub(super) const FILE_TEMPLATE: &str = "after_move:@@F|%(filepath)s";

#[derive(Debug, PartialEq)]
pub(super) enum Line {
    Progress(Event),
    File(PathBuf),
    Ignore,
}

/// yt-dlp prints `NA` for unknown values.
fn number(s: Option<&str>) -> Option<f64> {
    s?.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

pub(super) fn parse(line: &str) -> Line {
    if let Some(path) = line.strip_prefix("@@F|") {
        return Line::File(PathBuf::from(path));
    }
    if let Some(rest) = line.strip_prefix("@@P|") {
        let f: Vec<&str> = rest.split('|').collect();
        let get = |i: usize| number(f.get(i).copied());
        let total = get(2).or(get(3)).filter(|t| *t > 0.0);
        let fraction = match f.first() {
            Some(&"finished") => Some(1.0),
            _ => get(1).zip(total).map(|(d, t)| (d / t).min(1.0) as f32),
        };
        return Line::Progress(Event::Downloading {
            fraction,
            speed: get(4),
            eta: get(5).map(|v| v as u64),
            item: get(6).map(|v| v as u32),
            items: get(7).map(|v| v as u32),
        });
    }
    if let Some(rest) = line.strip_prefix("@@C|") {
        let processor = rest.split('|').nth(1).unwrap_or("");
        if rest.starts_with("started") && processor != "MoveFiles" {
            return Line::Progress(Event::Converting);
        }
    }
    Line::Ignore
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_protocol() {
        assert_eq!(
            parse("@@P|downloading|50|200|NA|1000.5|3|2|9"),
            Line::Progress(Event::Downloading {
                fraction: Some(0.25),
                speed: Some(1000.5),
                eta: Some(3),
                item: Some(2),
                items: Some(9)
            })
        );
        assert_eq!(
            parse("@@P|downloading|50|NA|NA|NA|NA|NA|NA"),
            Line::Progress(Event::Downloading { fraction: None, speed: None, eta: None, item: None, items: None })
        );
        assert_eq!(parse("@@F|C:\\a|b.mp3"), Line::File("C:\\a|b.mp3".into()));
        assert_eq!(parse("@@C|started|ExtractAudio"), Line::Progress(Event::Converting));
        assert_eq!(parse("@@C|started|MoveFiles"), Line::Ignore);
        assert_eq!(parse("[youtube] noise"), Line::Ignore);
    }
}
