//! Logica da busca: card "Top result" e buscas recentes (lista pura + adaptador de arquivo).

use std::path::PathBuf;

pub const MAX_RECENTS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Artist,
    Album,
    Track,
}

/// Escolhe o top result: nome igual (sem caixa) entre artistas, depois albuns, depois faixas;
/// senao o primeiro artista (senao o primeiro album, senao a primeira faixa).
pub fn top_result(query: &str, artists: &[&str], albums: &[&str], tracks: &[&str]) -> Option<(Kind, usize)> {
    let q = query.trim().to_lowercase();
    let exact = |names: &[&str]| names.iter().position(|n| n.trim().to_lowercase() == q);
    let first = |names: &[&str], k| (!names.is_empty()).then_some((k, 0));
    exact(artists)
        .map(|i| (Kind::Artist, i))
        .or_else(|| exact(albums).map(|i| (Kind::Album, i)))
        .or_else(|| exact(tracks).map(|i| (Kind::Track, i)))
        .or_else(|| first(artists, Kind::Artist))
        .or_else(|| first(albums, Kind::Album))
        .or_else(|| first(tracks, Kind::Track))
}

/// Rotulo do tipo no card.
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "artist" => "Artist",
        "album" => "Album",
        "track" => "Song",
        _ => "Playlist",
    }
}

/// URI de um item a partir do id/kind dos cards (faixas ja usam a URI como id).
pub fn uri_of(id: &str, kind: &str) -> String {
    if kind == "track" { id.to_owned() } else { format!("spotify:{kind}:{id}") }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub id: String,
    pub uri: String,
    pub kind: String,
    pub name: String,
    pub subtitle: String,
    pub image: String,
}

/// Poe o item na frente, sem repetir a URI, no maximo `MAX_RECENTS`.
pub fn push_front(list: &mut Vec<Recent>, item: Recent) {
    list.retain(|r| r.uri != item.uri);
    list.insert(0, item);
    list.truncate(MAX_RECENTS);
}

pub fn remove(list: &mut Vec<Recent>, uri: &str) {
    list.retain(|r| r.uri != uri);
}

pub fn to_json(list: &[Recent]) -> String {
    let items: Vec<serde_json::Value> = list
        .iter()
        .map(|r| serde_json::json!({"id": r.id, "uri": r.uri, "kind": r.kind, "name": r.name, "subtitle": r.subtitle, "image": r.image}))
        .collect();
    serde_json::Value::Array(items).to_string()
}

/// JSON invalido ou itens incompletos viram lista vazia / sao descartados; nunca entra em panico.
pub fn from_json(text: &str) -> Vec<Recent> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(text) else { return Vec::new() };
    let field = |v: &serde_json::Value, k: &str| v[k].as_str().map(str::to_owned);
    let parse = |v: &serde_json::Value| {
        Some(Recent {
            id: field(v, "id")?,
            uri: field(v, "uri")?,
            kind: field(v, "kind")?,
            name: field(v, "name")?,
            subtitle: field(v, "subtitle").unwrap_or_default(),
            image: field(v, "image").unwrap_or_default(),
        })
    };
    let mut out: Vec<Recent> = Vec::new();
    for r in items.iter().filter_map(parse) {
        if out.len() < MAX_RECENTS && !out.iter().any(|o| o.uri == r.uri) {
            out.push(r);
        }
    }
    out
}

// --- adaptador de arquivo: so em dirs::data_local_dir()/godrify, nunca em ~/.config/godrify ---

fn path() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("godrify").join("recent_searches.json"))
}

/// Teto do arquivo: 10 itens cabem com folga; maior que isso e lixo.
const MAX_FILE: u64 = 64 * 1024;

pub fn load() -> Vec<Recent> {
    let Some(p) = path() else { return Vec::new() };
    match std::fs::metadata(&p) {
        Ok(m) if m.len() <= MAX_FILE => {}
        _ => return Vec::new(),
    }
    std::fs::read_to_string(p).map(|t| from_json(&t)).unwrap_or_default()
}

pub fn save(list: &[Recent]) {
    let Some(p) = path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(p, to_json(list)) {
        eprintln!("recent searches: save failed: {e}");
    }
}

/// Itens falsos para GODRIFY_RECENTS=seed (so em memoria).
pub fn seed() -> Vec<Recent> {
    let mk = |id: &str, kind: &str, name: &str, sub: &str| Recent { id: id.into(), uri: uri_of(id, kind), kind: kind.into(), name: name.into(), subtitle: sub.into(), image: String::new() };
    vec![
        mk("1", "artist", "Daft Punk", "Artist"),
        mk("2", "album", "Discovery", "Album \u{2022} Daft Punk"),
        mk("3", "track", "Get Lucky", "Song \u{2022} Daft Punk"),
        mk("4", "playlist", "Chill Mix", "Playlist"),
        mk("5", "artist", "Radiohead", "Artist"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(n: usize) -> Recent {
        Recent { id: n.to_string(), uri: format!("spotify:artist:{n}"), kind: "artist".into(), name: format!("n{n}"), subtitle: "Artist".into(), image: String::new() }
    }

    #[test]
    fn top_prefers_exact_artist_then_album_then_track() {
        assert_eq!(top_result("Queen", &["Queens of", "QUEEN"], &["Queen"], &["Queen"]), Some((Kind::Artist, 1)));
        assert_eq!(top_result("queen", &["Other"], &["x", "Queen"], &["Queen"]), Some((Kind::Album, 1)));
        assert_eq!(top_result(" queen ", &["Other"], &["x"], &["a", "b", "Queen"]), Some((Kind::Track, 2)));
    }

    #[test]
    fn top_falls_back_to_first_artist_then_others() {
        assert_eq!(top_result("zzz", &["A", "B"], &["C"], &["D"]), Some((Kind::Artist, 0)));
        assert_eq!(top_result("zzz", &[], &["C"], &["D"]), Some((Kind::Album, 0)));
        assert_eq!(top_result("zzz", &[], &[], &["D"]), Some((Kind::Track, 0)));
        assert_eq!(top_result("zzz", &[], &[], &[]), None);
    }

    #[test]
    fn push_front_dedupes_moves_and_caps() {
        let mut l: Vec<Recent> = (0..10).map(rec).collect();
        push_front(&mut l, rec(5));
        assert_eq!(l.len(), 10);
        assert_eq!(l[0].id, "5");
        assert_eq!(l.iter().filter(|r| r.id == "5").count(), 1);
        push_front(&mut l, rec(99));
        assert_eq!(l.len(), MAX_RECENTS);
        assert_eq!(l[0].id, "99");
        assert!(!l.iter().any(|r| r.id == "9"));
    }

    #[test]
    fn remove_drops_by_uri() {
        let mut l = vec![rec(1), rec(2)];
        remove(&mut l, "spotify:artist:1");
        assert_eq!(l, vec![rec(2)]);
        remove(&mut l, "missing");
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn json_round_trips_and_corrupt_is_empty() {
        let l = vec![rec(1), rec(2)];
        assert_eq!(from_json(&to_json(&l)), l);
        assert!(from_json("").is_empty());
        assert!(from_json("{not json").is_empty());
        assert!(from_json("{\"a\":1}").is_empty());
        assert_eq!(from_json("[1, {\"id\":\"x\"}, null]"), Vec::new());
    }

    #[test]
    fn json_load_caps_and_dedupes() {
        let many: Vec<Recent> = (0..15).map(rec).chain(std::iter::once(rec(0))).collect();
        assert_eq!(from_json(&to_json(&many)).len(), MAX_RECENTS);
    }

    #[test]
    fn uri_of_keeps_track_uris() {
        assert_eq!(uri_of("spotify:track:9", "track"), "spotify:track:9");
        assert_eq!(uri_of("7", "album"), "spotify:album:7");
    }
}
