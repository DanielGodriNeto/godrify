//! Logica pura de ordenar e filtrar a lista de faixas aberta (playlist, Liked Songs, album).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Title,
    Album,
    Date,
    Duration,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Order {
    pub key: Key,
    pub desc: bool,
}

impl Key {
    /// Valor do Slint: 1 = Title, 2 = Album, 3 = Date added, 4 = Duration (0 = sem ordem).
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            1 => Some(Self::Title),
            2 => Some(Self::Album),
            3 => Some(Self::Date),
            4 => Some(Self::Duration),
            _ => None,
        }
    }
}

/// Estado do Slint (chave, descendente) -> ordem atual.
pub fn order_from_slint(key: i32, desc: bool) -> Option<Order> {
    Key::from_i32(key).map(|key| Order { key, desc })
}

/// Ordem atual -> (chave, descendente) do Slint.
pub fn order_to_slint(order: Option<Order>) -> (i32, bool) {
    match order {
        None => (0, false),
        Some(o) => (o.key as i32 + 1, o.desc),
    }
}

/// Clique num cabecalho: outro campo -> crescente; mesmo campo -> decrescente; de novo -> ordem original.
pub fn toggle(current: Option<Order>, clicked: Key) -> Option<Order> {
    match current {
        Some(o) if o.key == clicked && !o.desc => Some(Order { key: clicked, desc: true }),
        Some(o) if o.key == clicked => None,
        _ => Some(Order { key: clicked, desc: false }),
    }
}

/// Os campos de cada faixa que o filtro e a ordenacao leem. `added` = data ISO (ordena como texto).
pub struct Entry<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub added: &'a str,
    pub duration_ms: u64,
}

fn matches(e: &Entry, q_lower: &str) -> bool {
    [e.title, e.artist, e.album].iter().any(|t| t.to_lowercase().contains(q_lower))
}

fn compare(a: &Entry, b: &Entry, key: Key) -> std::cmp::Ordering {
    match key {
        Key::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
        Key::Album => a.album.to_lowercase().cmp(&b.album.to_lowercase()),
        Key::Date => a.added.cmp(b.added),
        Key::Duration => a.duration_ms.cmp(&b.duration_ms),
    }
}

/// Indices a mostrar, na ordem final. Sem ordem, mantem a original. A ordenacao e estavel (empates ficam na ordem da API).
pub fn visible(entries: &[Entry], order: Option<Order>, query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut idx: Vec<usize> = (0..entries.len()).filter(|&i| q.is_empty() || matches(&entries[i], &q)).collect();
    if let Some(o) = order {
        idx.sort_by(|&a, &b| {
            let ord = compare(&entries[a], &entries[b], o.key);
            if o.desc { ord.reverse() } else { ord }
        });
    }
    idx
}

/// "2026-12-05T10:00:00Z" -> "Dec 5, 2026"; texto que nao e data ISO volta vazio.
pub fn added_label(iso: &str) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut parts = iso.get(..10).unwrap_or_default().split('-');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else { return String::new() };
    let (Ok(m), Ok(d)) = (m.parse::<usize>(), d.parse::<u32>()) else { return String::new() };
    match MONTHS.get(m.wrapping_sub(1)) {
        Some(name) => format!("{name} {d}, {y}"),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e<'a>(title: &'a str, artist: &'a str, album: &'a str, added: &'a str, duration_ms: u64) -> Entry<'a> {
        Entry { title, artist, album, added, duration_ms }
    }

    fn sample() -> Vec<Entry<'static>> {
        vec![
            e("beta", "Zed", "Rock Album", "2024-01-02", 200_000),
            e("Alpha", "Amy", "Pop", "2024-03-01", 90_000),
            e("alpha", "Bob", "pop", "2023-12-31", 90_000),
            e("Gamma", "Cy", "Rock Album", "2024-01-02", 600_000),
        ]
    }

    #[test]
    fn no_order_keeps_original() {
        assert_eq!(visible(&sample(), None, ""), vec![0, 1, 2, 3]);
    }

    #[test]
    fn title_sort_ignores_case_and_is_stable() {
        assert_eq!(visible(&sample(), Some(Order { key: Key::Title, desc: false }), ""), vec![1, 2, 0, 3]);
        // desc inverte o criterio, mas empates (Alpha/alpha) seguem a ordem original
        assert_eq!(visible(&sample(), Some(Order { key: Key::Title, desc: true }), ""), vec![3, 0, 1, 2]);
    }

    #[test]
    fn duration_is_numeric_not_text() {
        assert_eq!(visible(&sample(), Some(Order { key: Key::Duration, desc: false }), ""), vec![1, 2, 0, 3]);
        assert_eq!(visible(&sample(), Some(Order { key: Key::Duration, desc: true }), ""), vec![3, 0, 1, 2]);
    }

    #[test]
    fn date_and_album_sort() {
        assert_eq!(visible(&sample(), Some(Order { key: Key::Date, desc: false }), ""), vec![2, 0, 3, 1]);
        assert_eq!(visible(&sample(), Some(Order { key: Key::Album, desc: false }), ""), vec![1, 2, 0, 3]);
    }

    #[test]
    fn toggle_cycles_asc_desc_original() {
        let a = toggle(None, Key::Title);
        assert_eq!(a, Some(Order { key: Key::Title, desc: false }));
        let d = toggle(a, Key::Title);
        assert_eq!(d, Some(Order { key: Key::Title, desc: true }));
        assert_eq!(toggle(d, Key::Title), None);
    }

    #[test]
    fn toggle_other_column_restarts_ascending() {
        let d = Some(Order { key: Key::Title, desc: true });
        assert_eq!(toggle(d, Key::Album), Some(Order { key: Key::Album, desc: false }));
    }

    #[test]
    fn slint_round_trip() {
        for o in [None, Some(Order { key: Key::Date, desc: true }), Some(Order { key: Key::Duration, desc: false })] {
            let (k, d) = order_to_slint(o);
            assert_eq!(order_from_slint(k, d), o);
        }
    }

    #[test]
    fn filter_matches_title_artist_album_case_insensitive() {
        assert_eq!(visible(&sample(), None, "  ROCK "), vec![0, 3]);
        assert_eq!(visible(&sample(), None, "amy"), vec![1]);
        assert_eq!(visible(&sample(), None, "GAMMA"), vec![3]);
        assert!(visible(&sample(), None, "zzz").is_empty());
    }

    #[test]
    fn filter_and_sort_combine() {
        assert_eq!(visible(&sample(), Some(Order { key: Key::Duration, desc: true }), "pop"), vec![1, 2]);
        assert_eq!(visible(&sample(), Some(Order { key: Key::Title, desc: true }), "rock"), vec![3, 0]);
    }

    #[test]
    fn added_label_formats_or_empties() {
        assert_eq!(added_label("2026-12-05T10:00:00Z"), "Dec 5, 2026");
        assert_eq!(added_label("2024-01-15"), "Jan 15, 2024");
        assert_eq!(added_label(""), "");
        assert_eq!(added_label("5 min ago"), "");
    }
}
