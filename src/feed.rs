//! Vistas "Recently played" e "Top tracks/artists": faixas de tempo, hora relativa e roteamento do "Show all".

/// Rotulo do chip e valor de `time_range` da Web API.
pub const RANGES: [(&str, &str); 3] = [("Last 4 weeks", "short_term"), ("Last 6 months", "medium_term"), ("All time", "long_term")];
/// Chip escolhido ao abrir (a API usa medium_term quando nada e informado).
pub const DEFAULT_RANGE: i32 = 1;

/// `time_range` do chip `i`; indice invalido cai no padrao.
pub fn range_api(i: i32) -> &'static str {
    let ix = usize::try_from(i).ok().filter(|&ix| ix < RANGES.len()).unwrap_or(DEFAULT_RANGE as usize);
    RANGES[ix].1
}

/// "5 min ago", "3 hours ago"...; instantes no futuro (relogio torto) contam como agora.
pub fn relative_time(now_s: i64, then_s: i64) -> String {
    let secs = (now_s - then_s).max(0);
    let plural = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => plural(secs / 3600, "hour"),
        86_400..604_800 => plural(secs / 86_400, "day"),
        _ => plural(secs / 604_800, "week"),
    }
}

/// `played_at` da API (RFC 3339) em texto relativo; vazio se nao der para ler.
pub fn played_ago(iso: &str, now_s: i64) -> String {
    chrono::DateTime::parse_from_rfc3339(iso).map(|t| relative_time(now_s, t.timestamp())).unwrap_or_default()
}

/// Tira repetidas pela chave, mantendo a primeira ocorrencia e a ordem.
pub fn dedupe_by_key<T>(items: Vec<T>, key: impl Fn(&T) -> &str) -> Vec<T> {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().filter(|i| seen.insert(key(i).to_owned())).collect()
}

/// O "Show all" da Home manda o titulo da prateleira; estas ganham vista propria.
pub fn canonical(view: &str, id: &str) -> (String, String) {
    let (view, id) = match (view, id) {
        ("grid", "Recently played") => ("recent", ""),
        ("grid", "Your top tracks") => ("top", "tracks"),
        ("grid", "Your top artists") => ("top", "artists"),
        other => other,
    };
    (view.to_owned(), id.to_owned())
}

/// Vista do Slint que mostra a pagina: lista de faixas, grade ou a propria.
pub fn slint_view(view: &str, id: &str) -> String {
    match (view, id) {
        ("recent" | "top", "tracks" | "") | ("show", _) => "list".into(),
        ("top", "artists") => "grid".into(),
        _ => view.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_maps_chip_to_api_value_and_falls_back() {
        assert_eq!(range_api(0), "short_term");
        assert_eq!(range_api(1), "medium_term");
        assert_eq!(range_api(2), "long_term");
        assert_eq!(range_api(-1), "medium_term");
        assert_eq!(range_api(3), "medium_term");
    }

    #[test]
    fn relative_time_buckets() {
        assert_eq!(relative_time(1000, 1000), "just now");
        assert_eq!(relative_time(1000, 2000), "just now");
        assert_eq!(relative_time(1000, 1000 - 59), "just now");
        assert_eq!(relative_time(1000, 1000 - 60), "1 min ago");
        assert_eq!(relative_time(10_000, 10_000 - 3599), "59 min ago");
        assert_eq!(relative_time(10_000, 10_000 - 3600), "1 hour ago");
        assert_eq!(relative_time(100_000, 100_000 - 7200), "2 hours ago");
        assert_eq!(relative_time(1_000_000, 1_000_000 - 86_400), "1 day ago");
        assert_eq!(relative_time(1_000_000, 1_000_000 - 3 * 86_400), "3 days ago");
        assert_eq!(relative_time(10_000_000, 10_000_000 - 604_800), "1 week ago");
        assert_eq!(relative_time(10_000_000, 10_000_000 - 3 * 604_800), "3 weeks ago");
    }

    #[test]
    fn played_ago_parses_iso_or_returns_empty() {
        // 2026-12-05T10:00:00Z = 1796464800
        assert_eq!(played_ago("2026-12-05T10:00:00.123Z", 1_796_464_800 + 600), "10 min ago");
        assert_eq!(played_ago("garbage", 0), "");
        assert_eq!(played_ago("", 0), "");
    }

    #[test]
    fn dedupe_keeps_first_occurrence_in_order() {
        let out = dedupe_by_key(vec!["a", "b", "a", "c", "b"], |s| s);
        assert_eq!(out, ["a", "b", "c"]);
        assert!(dedupe_by_key(Vec::<&str>::new(), |s| s).is_empty());
    }

    #[test]
    fn show_all_titles_route_to_feeds() {
        assert_eq!(canonical("grid", "Recently played"), ("recent".into(), String::new()));
        assert_eq!(canonical("grid", "Your top artists"), ("top".into(), "artists".into()));
        assert_eq!(canonical("grid", "Your top tracks"), ("top".into(), "tracks".into()));
        assert_eq!(canonical("grid", "Your playlists"), ("grid".into(), "Your playlists".into()));
        assert_eq!(canonical("album", "x"), ("album".into(), "x".into()));
    }

    #[test]
    fn feeds_pick_slint_view() {
        assert_eq!(slint_view("recent", ""), "list");
        assert_eq!(slint_view("top", "tracks"), "list");
        assert_eq!(slint_view("show", "abc"), "list");
        assert_eq!(slint_view("top", "artists"), "grid");
        assert_eq!(slint_view("home", ""), "home");
    }
}
