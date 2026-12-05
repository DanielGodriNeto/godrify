//! Logica pura do painel "Your Library": filtro por tipo, busca por nome e ordenacao.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Playlists,
    Albums,
    Podcasts,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Recents,
    Alphabetical,
    Creator,
}

impl Filter {
    /// Valor do Slint: 0 = nenhum, 1 = Playlists, 2 = Albums, 3 = Podcasts.
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Playlists,
            2 => Self::Albums,
            3 => Self::Podcasts,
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

/// Modo de exibicao da lista. O discriminante e o valor do Slint (`lib-view`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    List = 0,
    Compact = 1,
    Grid = 2,
}

impl ViewMode {
    /// Gancho de teste GODRIFY_LIBVIEW: list | compact | grid.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "list" => Some(Self::List),
            "compact" => Some(Self::Compact),
            "grid" => Some(Self::Grid),
            _ => None,
        }
    }
}

/// Grade da Library (SPEC: 4/2/1 colunas, padding 16/24). O SPEC nao da os limites de largura;
/// estes sao nossos: ate 200 uma coluna, ate 360 duas, acima disso quatro.
pub fn grid_columns(width: f32) -> i32 {
    match width {
        w if w < 200.0 => 1,
        w if w < 360.0 => 2,
        _ => 4,
    }
}

/// Padding da grade: 24 com 4 colunas, 16 nas outras.
pub fn grid_pad(width: f32) -> f32 {
    if grid_columns(width) == 4 { 24.0 } else { 16.0 }
}

/// Gancho de teste GODRIFY_LIBCOLLAPSED: so "1" recolhe.
pub fn collapsed_from_env(v: Option<&str>) -> bool {
    v == Some("1")
}

/// Os campos de cada item que o filtro e a ordenacao leem. `kind` = "playlist", "album" ou "show".
pub struct Entry<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub creator: &'a str,
}

fn contains_ci(text: &str, needle_lower: &str) -> bool {
    text.to_lowercase().contains(needle_lower)
}

/// Liked Songs fica fixo no topo, salvo com o filtro Albums/Podcasts ou uma busca que nao casa com o nome.
pub fn liked_visible(filter: Filter, query: &str) -> bool {
    !matches!(filter, Filter::Albums | Filter::Podcasts) && contains_ci("Liked Songs", query.trim().to_lowercase().as_str())
}

/// Indices dos itens a mostrar, na ordem final. `Recents` mantem a ordem original (a da API).
pub fn visible(entries: &[Entry], filter: Filter, query: &str, sort: Sort) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut idx: Vec<usize> = (0..entries.len())
        .filter(|&i| match filter {
            Filter::All => true,
            Filter::Playlists => entries[i].kind == "playlist",
            Filter::Albums => entries[i].kind == "album",
            Filter::Podcasts => entries[i].kind == "show",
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
            Entry { kind: "show", name: "Rock Talk", creator: "Acme" },
        ]
    }

    #[test]
    fn no_filter_keeps_api_order() {
        assert_eq!(visible(&sample(), Filter::All, "", Sort::Recents), vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn filters_by_kind() {
        assert_eq!(visible(&sample(), Filter::Playlists, "", Sort::Recents), vec![0, 2]);
        assert_eq!(visible(&sample(), Filter::Albums, "", Sort::Recents), vec![1, 3]);
        assert_eq!(visible(&sample(), Filter::Podcasts, "", Sort::Recents), vec![4]);
    }

    #[test]
    fn query_is_case_insensitive_and_trimmed() {
        assert_eq!(visible(&sample(), Filter::All, "  ROCK ", Sort::Recents), vec![0, 3, 4]);
        assert_eq!(visible(&sample(), Filter::Albums, "rock", Sort::Recents), vec![3]);
        assert!(visible(&sample(), Filter::All, "zzz", Sort::Recents).is_empty());
    }

    #[test]
    fn sorts_alphabetically_ignoring_case() {
        assert_eq!(visible(&sample(), Filter::All, "", Sort::Alphabetical), vec![1, 2, 3, 0, 4]);
    }

    #[test]
    fn sorts_by_creator() {
        assert_eq!(visible(&sample(), Filter::All, "", Sort::Creator), vec![4, 2, 3, 1, 0]);
    }

    #[test]
    fn liked_pinned_rules() {
        assert!(liked_visible(Filter::All, ""));
        assert!(liked_visible(Filter::Playlists, "liked"));
        assert!(!liked_visible(Filter::Albums, ""));
        assert!(!liked_visible(Filter::Podcasts, ""));
        assert!(!liked_visible(Filter::All, "rock"));
    }

    #[test]
    fn view_mode_parses_env_values_and_matches_slint_ints() {
        assert_eq!(ViewMode::parse("list"), Some(ViewMode::List));
        assert_eq!(ViewMode::parse("compact"), Some(ViewMode::Compact));
        assert_eq!(ViewMode::parse("grid"), Some(ViewMode::Grid));
        assert_eq!(ViewMode::parse("Grid"), None);
        assert_eq!(ViewMode::parse(""), None);
        assert_eq!((ViewMode::List as i32, ViewMode::Compact as i32, ViewMode::Grid as i32), (0, 1, 2));
    }

    #[test]
    fn grid_columns_follow_breakpoints() {
        assert_eq!(grid_columns(50.0), 1);
        assert_eq!(grid_columns(199.9), 1);
        assert_eq!(grid_columns(200.0), 2);
        assert_eq!(grid_columns(232.0), 2);
        assert_eq!(grid_columns(359.9), 2);
        assert_eq!(grid_columns(360.0), 4);
        assert_eq!(grid_columns(900.0), 4);
    }

    #[test]
    fn grid_pad_is_24_only_with_four_columns() {
        assert_eq!((grid_pad(150.0), grid_pad(232.0), grid_pad(360.0)), (16.0, 16.0, 24.0));
    }

    #[test]
    fn collapsed_env_only_accepts_one() {
        assert!(collapsed_from_env(Some("1")));
        assert!(!collapsed_from_env(Some("0")));
        assert!(!collapsed_from_env(Some("true")));
        assert!(!collapsed_from_env(None));
    }

    #[test]
    fn int_conversions() {
        assert_eq!(Filter::from_i32(2), Filter::Albums);
        assert_eq!(Filter::from_i32(3), Filter::Podcasts);
        assert_eq!(Filter::from_i32(9), Filter::All);
        assert_eq!(Sort::from_i32(2), Sort::Creator);
        assert_eq!(Sort::from_i32(-1), Sort::Recents);
    }
}
