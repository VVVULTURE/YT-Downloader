//! Picks the right video out of a list of search results.

use crate::model::Mode;

/// One search result.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct Candidate {
    pub id: String,
    pub title: Option<String>,
    pub channel: Option<String>,
    pub uploader: Option<String>,
}

impl Candidate {
    fn title_lc(&self) -> String {
        self.title.as_deref().unwrap_or("").to_lowercase()
    }
    fn channel_lc(&self) -> String {
        self.channel.as_deref().or(self.uploader.as_deref()).unwrap_or("").to_lowercase()
    }
}

/// Words that mark a result as something other than the official music video.
const BLACKLIST: [&str; 10] =
    ["live", "concert", "performance", "stage", "acoustic", "cover", "karaoke", "remix", "reaction", "instrumental"];
/// Phrases that mark the official video; the strongest match counts once.
const WHITELIST: [(&str, i64); 3] = [("official music video", 20), ("official video", 15), ("music video", 8)];

pub fn search_limit(mode: Mode) -> u32 {
    match mode {
        Mode::Music => 10,
        Mode::Video => 20,
    }
}

/// The YouTube search for a name/title pair, or `None` when both are empty.
pub fn search_query(mode: Mode, name: &str, title: &str) -> Option<String> {
    let (name, title) = (name.trim(), title.trim());
    Some(match (name.is_empty(), title.is_empty(), mode) {
        (false, false, _) => format!("{name} {title}"),
        (false, true, Mode::Music) => format!("'{name}' official music video"),
        (false, true, Mode::Video) => format!("'{name}' official videos"),
        (true, false, Mode::Music) => format!("'{title}' song official"),
        (true, false, Mode::Video) => format!("'{title}' video official"),
        (true, true, _) => return None,
    })
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

pub fn score_music(c: &Candidate, artist: &str, song: &str) -> i64 {
    let (title, channel) = (c.title_lc(), c.channel_lc());
    let (artist, song) = (artist.trim().to_lowercase(), song.trim().to_lowercase());

    let mut score = (similarity(&song, &title) * 40.0) as i64;
    if !artist.is_empty() && channel.contains(&artist) {
        score += 25;
    }
    if channel.contains("vevo") {
        score += 10;
    }
    for bad in BLACKLIST {
        // Whole words only ("Alive" is not "live"), and never a word the user
        // asked for ("Live and Let Die").
        let asked = words(&song).chain(words(&artist)).any(|w| w == bad);
        if !asked && words(&title).any(|w| w == bad) {
            score -= 20;
        }
    }
    score + WHITELIST.iter().find(|(p, _)| title.contains(p)).map_or(0, |(_, bonus)| *bonus)
}

pub fn score_video(c: &Candidate, creator: &str, title_query: &str) -> i64 {
    let creator = creator.trim().to_lowercase();
    let mut score = 15;
    if !creator.is_empty() && c.channel_lc().contains(&creator) {
        score += 30;
    }
    score + (similarity(&title_query.trim().to_lowercase(), &c.title_lc()) * 45.0) as i64
}

/// Index of the best candidate; the earlier result wins a tie.
pub fn best_match(mode: Mode, list: &[Candidate], name: &str, title: &str) -> Option<usize> {
    let score = |c: &Candidate| match mode {
        Mode::Music => score_music(c, name, title),
        Mode::Video => score_video(c, name, title),
    };
    list.iter()
        .enumerate()
        .filter(|(_, c)| !c.id.is_empty())
        .max_by_key(|(i, c)| (score(c), std::cmp::Reverse(*i)))
        .map(|(i, _)| i)
}

/// Ratcliff/Obershelp ratio, the measure Python's `difflib.SequenceMatcher`
/// uses (its "autojunk" heuristic only starts at 200 characters and is left out).
pub fn similarity(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    2.0 * matching(&a, &b) as f64 / (a.len() + b.len()) as f64
}

fn matching(a: &[char], b: &[char]) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    // Longest common block, preferring the earliest start in `a`, then `b`.
    let (mut best, mut ai, mut bi) = (0, 0, 0);
    let mut row = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        for j in (0..b.len()).rev() {
            row[j + 1] = if ca == b[j] { row[j] + 1 } else { 0 };
            let len = row[j + 1];
            if len == 0 {
                continue;
            }
            let (sa, sb) = (i + 1 - len, j + 1 - len);
            if len > best || (len == best && (sa, sb) < (ai, bi)) {
                (best, ai, bi) = (len, sa, sb);
            }
        }
    }
    if best == 0 {
        return 0;
    }
    best + matching(&a[..ai], &b[..bi]) + matching(&a[ai + best..], &b[bi + best..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: &str, title: &str, channel: &str) -> Candidate {
        Candidate { id: id.into(), title: Some(title.into()), channel: Some(channel.into()), uploader: None }
    }

    #[test]
    fn similarity_matches_python_difflib() {
        // Values produced by difflib.SequenceMatcher(None, a, b).ratio().
        for (a, b, want) in [
            ("abcd", "bcde", 0.75),
            ("hello", "adele - hello (official music video)", 0.2439024390),
            ("private", "public", 0.3076923077),
            ("", "x", 0.0),
        ] {
            assert!((similarity(a, b) - want).abs() < 1e-9, "{a:?} {b:?}: {}", similarity(a, b));
        }
    }

    #[test]
    fn official_video_beats_live_cover_and_karaoke() {
        let list = [
            c("live", "Adele - Hello (Live at the Royal Albert Hall)", "Adele"),
            c("cover", "Hello - Adele cover by Someone", "Someone"),
            c("kar", "Adele Hello Karaoke Version", "Sing King"),
            c("ok", "Adele - Hello (Official Music Video)", "AdeleVEVO"),
        ];
        assert_eq!(best_match(Mode::Music, &list, "Adele", "Hello"), Some(3));
    }

    #[test]
    fn blacklist_uses_whole_words_and_respects_the_song_name() {
        let alive = c("a", "Pearl Jam - Alive", "PearlJam");
        assert!(score_music(&alive, "Pearl Jam", "Alive") > 0);
        let lald = c("a", "Wings - Live and Let Die", "Wings");
        let same_without_word = score_music(&lald, "Wings", "Live and Let Die");
        let penalised = score_music(&lald, "Wings", "Let Die");
        assert!(same_without_word >= penalised + 20);
    }

    #[test]
    fn video_prefers_matching_creator() {
        let list = [
            c("1", "RTX 5090 benchmarks", "Random Channel"),
            c("2", "RTX 5090 review and benchmarks", "Linus Tech Tips"),
        ];
        assert_eq!(best_match(Mode::Video, &list, "linus tech tips", "RTX 5090 benchmarks"), Some(1));
    }

    #[test]
    fn ties_keep_search_order_and_empty_ids_are_skipped() {
        let list = [c("", "x", "y"), c("1", "same", "ch"), c("2", "same", "ch")];
        assert_eq!(best_match(Mode::Video, &list, "", "same"), Some(1));
    }

    #[test]
    fn queries_follow_the_original_forms() {
        assert_eq!(search_query(Mode::Music, "A", "B").unwrap(), "A B");
        assert_eq!(search_query(Mode::Music, "A", "").unwrap(), "'A' official music video");
        assert_eq!(search_query(Mode::Music, "", "B").unwrap(), "'B' song official");
        assert_eq!(search_query(Mode::Video, "A", " ").unwrap(), "'A' official videos");
        assert_eq!(search_query(Mode::Video, "", "B").unwrap(), "'B' video official");
        assert_eq!(search_query(Mode::Video, "", ""), None);
    }
}
