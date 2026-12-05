//! Podcasts: parse de shows e episodios da Web API, rotulos de duracao e descricao.
use crate::spotify::{PlaylistRow, TrackRow, json_images, long_date, pick_cover, pick_large};
use serde_json::Value;

/// Descricao longa demais nao cabe no rodape da pagina do show.
const ABOUT_MAX: usize = 400;
/// Tamanho da linha de descricao de cada episodio.
const BLURB_MAX: usize = 110;

/// Show da API (`me/shows` -> `item.show`). Reusa `PlaylistRow`: owner = publisher, total = episodios.
pub fn show_row(v: &Value) -> Option<PlaylistRow> {
    Some(PlaylistRow {
        id: v["id"].as_str()?.to_owned(),
        name: v["name"].as_str()?.to_owned(),
        owner: v["publisher"].as_str().unwrap_or_default().to_owned(),
        cover_url: pick_large(json_images(&v["images"])),
        total: v["total_episodes"].as_u64().unwrap_or(0) as u32,
    })
}

/// Shows de uma pagina de `me/shows` (itens sem `show` sao ignorados).
pub fn saved_shows(page: &Value) -> Vec<PlaylistRow> {
    page["items"].as_array().into_iter().flatten().filter_map(|i| show_row(&i["show"])).collect()
}

/// Episodio como linha de lista: `artist` leva a descricao curta e `date` a data de lancamento.
pub fn episode_row(v: &Value, show: &str) -> Option<TrackRow> {
    Some(TrackRow {
        title: v["name"].as_str()?.to_owned(),
        artist: blurb(v["description"].as_str().unwrap_or_default(), BLURB_MAX),
        uri: v["uri"].as_str()?.to_owned(),
        album: show.to_owned(),
        duration_ms: v["duration_ms"].as_u64().unwrap_or(0),
        date: long_date(v["release_date"].as_str().unwrap_or_default()),
        ..Default::default()
    })
}

/// Episodio tocando agora: `artist` leva o nome do show; a capa e a do episodio, ou a do show se faltar.
pub fn playing_episode_row(
    id: &str,
    title: &str,
    show: &str,
    images: Vec<(String, u32)>,
    show_images: Vec<(String, u32)>,
    duration_ms: u64,
) -> TrackRow {
    let images = if images.is_empty() { show_images } else { images };
    TrackRow {
        title: title.to_owned(),
        artist: show.to_owned(),
        uri: format!("spotify:episode:{id}"),
        duration_ms,
        cover_url: pick_cover(images.into_iter()),
        ..Default::default()
    }
}

/// Episodios de uma pagina (`items`); a API as vezes manda itens nulos.
pub fn episode_rows(items: &Value, show: &str) -> Vec<TrackRow> {
    items.as_array().into_iter().flatten().filter_map(|e| episode_row(e, show)).collect()
}

/// "45 sec", "52 min", "1 hr 5 min": a duracao como o app oficial mostra nos episodios.
pub fn duration_label(ms: u64) -> String {
    let secs = ms / 1000;
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    match (h, m) {
        (0, 0) => format!("{secs} sec"),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} hr {m} min"),
    }
}

/// Texto numa linha so (espacos e quebras viram um espaco), cortado em `max` letras com reticencias.
pub fn blurb(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// Descricao do show para o rodape, so se for curta.
pub fn about(description: &str) -> Option<String> {
    let text = description.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty() && text.chars().count() <= ABOUT_MAX).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn show_row_reads_publisher_cover_and_total() {
        let v = json!({"id": "s1", "name": "Tech", "publisher": "Acme", "total_episodes": 42,
            "images": [{"url": "big", "width": 640}, {"url": "mid", "width": 300}]});
        let r = show_row(&v).unwrap();
        assert_eq!((r.id.as_str(), r.name.as_str(), r.owner.as_str(), r.total), ("s1", "Tech", "Acme", 42));
        assert_eq!(r.cover_url, "mid");
    }

    #[test]
    fn show_row_needs_id_and_name_and_defaults_the_rest() {
        assert!(show_row(&json!({"name": "x"})).is_none());
        let r = show_row(&json!({"id": "s", "name": "n"})).unwrap();
        assert_eq!((r.owner.as_str(), r.cover_url.as_str(), r.total), ("", "", 0));
    }

    #[test]
    fn saved_shows_skips_items_without_a_show() {
        let page = json!({"items": [{"show": {"id": "a", "name": "A"}}, {"show": null}, {}, {"show": {"id": "b", "name": "B"}}]});
        let ids: Vec<String> = saved_shows(&page).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["a", "b"]);
        assert!(saved_shows(&json!({})).is_empty());
    }

    #[test]
    fn episode_row_maps_fields() {
        let v = json!({"name": "Ep 1", "uri": "spotify:episode:e1", "description": "Hello\n  world", "duration_ms": 3_000_000, "release_date": "2024-03-04"});
        let r = episode_row(&v, "Tech").unwrap();
        assert_eq!((r.title.as_str(), r.uri.as_str(), r.artist.as_str()), ("Ep 1", "spotify:episode:e1", "Hello world"));
        assert_eq!((r.date.as_str(), r.album.as_str(), r.duration_ms), ("March 4, 2024", "Tech", 3_000_000));
    }

    #[test]
    fn episode_rows_drop_null_and_incomplete_items() {
        let items = json!([null, {"name": "no uri"}, {"name": "ok", "uri": "spotify:episode:x"}]);
        let rows = episode_rows(&items, "S");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "ok");
        assert!(episode_rows(&json!(null), "S").is_empty());
    }

    #[test]
    fn duration_label_picks_unit() {
        assert_eq!(duration_label(0), "0 sec");
        assert_eq!(duration_label(45_999), "45 sec");
        assert_eq!(duration_label(60_000), "1 min");
        assert_eq!(duration_label(3_120_000), "52 min");
        assert_eq!(duration_label(3_900_000), "1 hr 5 min");
        assert_eq!(duration_label(7_200_000), "2 hr 0 min");
    }

    #[test]
    fn blurb_flattens_and_truncates_on_letters() {
        assert_eq!(blurb("  a \n b  ", 10), "a b");
        assert_eq!(blurb("abcdefghij", 10), "abcdefghij");
        assert_eq!(blurb("abcde fghij", 6), "abcde\u{2026}");
        assert_eq!(blurb("\u{e9}\u{e9}\u{e9}\u{e9}", 2), "\u{e9}\u{e9}\u{2026}");
        assert_eq!(blurb("", 5), "");
    }

    #[test]
    fn about_only_for_short_nonempty_text() {
        assert_eq!(about("  Weekly\n tech  ").as_deref(), Some("Weekly tech"));
        assert_eq!(about("   "), None);
        assert_eq!(about(&"x".repeat(ABOUT_MAX)).map(|t| t.len()), Some(ABOUT_MAX));
        assert_eq!(about(&"x".repeat(ABOUT_MAX + 1)), None);
    }

    #[test]
    fn episode_paging_follows_the_total() {
        let items: Vec<Value> = (0..50).map(|i| json!({"uri": format!("e{i}")})).collect();
        let page = json!({"total": 120, "items": items});
        assert_eq!(crate::spotify::next_track_offset(&page, 0), Some(50));
        assert_eq!(crate::spotify::next_track_offset(&page, 100), None);
    }

    #[test]
    fn playing_episode_fills_uri_show_and_cover() {
        let ep = vec![("big".to_owned(), 640), ("small".to_owned(), 64)];
        let show = vec![("show".to_owned(), 64)];
        let row = playing_episode_row("e1", "Title", "The Show", ep, show.clone(), 5);
        assert_eq!((row.uri.as_str(), row.artist.as_str(), row.cover_url.as_str()), ("spotify:episode:e1", "The Show", "small"));
        let row = playing_episode_row("e1", "Title", "The Show", vec![], show, 5);
        assert_eq!(row.cover_url, "show");
    }
}
