//! Logica pura do painel "Your Library": filtro por tipo, busca por nome e ordenacao.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Playlists,
    Albums,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Recents,
    Alphabetical,
    Creator,
}

impl Filter {
    /// Valor do Slint: 0 = nenhum, 1 = Playlists, 2 = Albums.
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Playlists,
            2 => Self::Albums,
            _ => Self::All,
        }
    }
}

impl Sort {
    /// Valor do Slint: 0 = Recents, 1 = Alphabetical, 2 = Creator.
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Alphabetical,
            2 => Self::Creator,
            _ => Self::Recents,
        }
    }
}

/// Os campos de cada item que o filtro e a ordenacao leem. `kind` = "playlist" ou "album".
pub struct Entry<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub creator: &'a str,
}

fn contains_ci(text: &str, needle_lower: &str) -> bool {
    text.to_lowercase().contains(needle_lower)
}

/// Liked Songs fica fixo no topo, salvo com o filtro Albums ou uma busca que nao casa com o nome.
pub fn liked_visible(filter: Filter, query: &str) -> bool {
    filter != Filter::Albums && contains_ci("Liked Songs", query.trim().to_lowercase().as_str())
}

/// Indices dos itens a mostrar, na ordem final. `Recents` mantem a ordem original (a da API).
pub fn visible(entries: &[Entry], filter: Filter, query: &str, sort: Sort) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut idx: Vec<usize> = (0..entries.len())
        .filter(|&i| match filter {
            Filter::All => true,
            Filter::Playlists => entries[i].kind == "playlist",
            Filter::Albums => entries[i].kind == "album",
        })
        .filter(|&i| contains_ci(entries[i].name, &q))
        .collect();
    match sort {
        Sort::Recents => {}
        Sort::Alphabetical => idx.sort_by_cached_key(|&i| entries[i].name.to_lowercase()),
        Sort::Creator => idx.sort_by_cached_key(|&i| (entries[i].creator.to_lowercase(), entries[i].name.to_lowercase())),
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Entry<'static>> {
        vec![
            Entry { kind: "playlist", name: "Rock Mix", creator: "zed" },
            Entry { kind: "album", name: "abbey road", creator: "The Beatles" },
            Entry { kind: "playlist", name: "Chill", creator: "Ann" },
            Entry { kind: "album", name: "Rock Album", creator: "Band" },
        ]
    }

    #[test]
    fn no_filter_keeps_api_order() {
        assert_eq!(visible(&sample(), Filter::All, "", Sort::Recents), vec![0, 1, 2, 3]);
    }

    #[test]
    fn filters_by_kind() {
        assert_eq!(visible(&sample(), Filter::Playlists, "", Sort::Recents), vec![0, 2]);
        assert_eq!(visible(&sample(), Filter::Albums, "", Sort::Recents), vec![1, 3]);
    }

    #[test]
    fn query_is_case_insensitive_and_trimmed() {
        assert_eq!(visible(&sample(), Filter::All, "  ROCK ", Sort::Recents), vec![0, 3]);
        assert_eq!(visible(&sample(), Filter::Albums, "rock", Sort::Recents), vec![3]);
        assert!(visible(&sample(), Filter::All, "zzz", Sort::Recents).is_empty());
    }

    #[test]
    fn sorts_alphabetically_ignoring_case() {
        assert_eq!(visible(&sample(), Filter::All, "", Sort::Alphabetical), vec![1, 2, 3, 0]);
    }

    #[test]
    fn sorts_by_creator() {
        assert_eq!(visible(&sample(), Filter::All, "", Sort::Creator), vec![2, 3, 1, 0]);
    }

    #[test]
    fn liked_pinned_rules() {
        assert!(liked_visible(Filter::All, ""));
        assert!(liked_visible(Filter::Playlists, "liked"));
        assert!(!liked_visible(Filter::Albums, ""));
        assert!(!liked_visible(Filter::All, "rock"));
    }

    #[test]
    fn int_conversions() {
        assert_eq!(Filter::from_i32(2), Filter::Albums);
        assert_eq!(Filter::from_i32(9), Filter::All);
        assert_eq!(Sort::from_i32(2), Sort::Creator);
        assert_eq!(Sort::from_i32(-1), Sort::Recents);
    }
}
