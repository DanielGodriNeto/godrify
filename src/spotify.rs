//! Camada fina sobre a Web API do Spotify (rspotify, PKCE).
//! O audio toca no app oficial (o librespot foi bloqueado pelo Spotify); aqui so controlamos.
use rspotify::{
    AuthCodePkceSpotify, Config, Credentials, OAuth,
    model::{
        AlbumId, ArtistId, DeviceType, EpisodeId, FullTrack, Image, LibraryId, Offset, PlayContextId, PlayableId, PlayableItem, PlaylistId, RepeatState, SearchResult,
        SearchType, TrackId,
    },
    prelude::*,
    scopes,
};
use crate::podcast;
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
};

const REDIRECT: &str = "http://127.0.0.1:8888/callback";

#[derive(Default)]
pub struct TrackRow {
    pub title: String,
    pub artist: String,
    pub uri: String,
    pub album: String,
    pub album_id: String,
    pub artist_id: String,
    pub duration_ms: u64,
    pub cover_url: String,
    /// Texto da coluna de data ("played at" relativo nas Recentes); vazio nas outras listas.
    pub date: String,
    /// Quando foi adicionada (ISO, so Liked/playlists); chave da ordenacao "Date added".
    pub added: String,
}

pub struct PlaylistRow {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub cover_url: String,
    pub total: u32,
}

pub struct ArtistRow {
    pub id: String,
    pub name: String,
    pub cover_url: String,
}

pub struct AlbumData {
    /// `tracks.total` do album (pode passar de rows.len() se passar do limite de paginas).
    pub total: usize,
    pub name: String,
    pub artist: String,
    pub year: String,
    /// Data de lancamento longa ("March 4, 2016") e linhas de copyright ("© 2016 X").
    pub date_long: String,
    pub copyrights: Vec<String>,
    pub cover_url: String,
    pub rows: Vec<TrackRow>,
}

#[derive(Clone)]
pub struct AlbumRow {
    pub id: String,
    pub name: String,
    pub year: String,
    /// `release_date` crua (YYYY, YYYY-MM ou YYYY-MM-DD): ordena como texto.
    pub date: String,
    /// `album_group` (album, single, compilation); cai em `album_type` quando a API nao manda.
    pub group: String,
    /// `album_type` (album, single, compilation): rotulo dos cards de "appears_on", cujo grupo nao diz o tipo.
    pub album_type: String,
    pub tracks: u32,
    pub cover_url: String,
}

impl AlbumRow {
    /// Rotulo do app oficial. A API nao tem tipo EP: single com 4+ faixas conta como EP.
    pub fn label(&self) -> &'static str {
        let kind = if self.group == "appears_on" { &self.album_type } else { &self.group };
        match kind.as_str() {
            "single" if self.tracks >= 4 => "EP",
            "single" => "Single",
            "compilation" => "Compilation",
            _ => "Album",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiscoFilter {
    Popular,
    Albums,
    Singles,
    Compilations,
    AppearsOn,
}

impl DiscoFilter {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Albums,
            2 => Self::Singles,
            3 => Self::Compilations,
            4 => Self::AppearsOn,
            _ => Self::Popular,
        }
    }
}

const POPULAR_MAX: usize = 10;

fn newest_first(rows: &[AlbumRow], group: &str) -> Vec<AlbumRow> {
    let mut out: Vec<AlbumRow> = rows.iter().filter(|r| r.group == group).cloned().collect();
    out.sort_by(|a, b| b.date.cmp(&a.date));
    out
}

/// Titulo sem prefixo "Artista | " e sem sufixos de edicao: minusculo, cortado no primeiro " (", " [" ou " - ".
fn base_title(name: &str) -> String {
    let lower = name.to_lowercase();
    let lower = lower.rsplit(" | ").next().unwrap_or(&lower);
    let cut = [" (", " [", " - "].iter().filter_map(|m| lower.find(m)).min().unwrap_or(lower.len());
    lower[..cut].trim().to_owned()
}

/// Cards da fileira para o chip escolhido.
/// ponytail: "Popular releases" nao tem ranking real na API (nao ha popularidade de album);
/// aproximamos: lancamento mais recente, depois albuns, depois singles, ate 10, sem repetir.
pub fn disco_select(rows: &[AlbumRow], filter: DiscoFilter) -> Vec<AlbumRow> {
    match filter {
        DiscoFilter::Albums => newest_first(rows, "album"),
        DiscoFilter::Singles => newest_first(rows, "single"),
        DiscoFilter::Compilations => newest_first(rows, "compilation"),
        DiscoFilter::AppearsOn => newest_first(rows, "appears_on"),
        DiscoFilter::Popular => {
            let mut all: Vec<AlbumRow> = rows.iter().filter(|r| r.group != "appears_on").cloned().collect();
            all.sort_by(|a, b| b.date.cmp(&a.date));
            let mut ordered: Vec<AlbumRow> = all.first().cloned().into_iter().collect();
            ordered.extend(newest_first(rows, "album"));
            ordered.extend(newest_first(rows, "single"));
            let mut out: Vec<AlbumRow> = Vec::new();
            for r in ordered {
                // Mesma obra (edicoes): fica na posicao da primeira, com a edicao mais antiga.
                match out.iter_mut().find(|o| base_title(&o.name) == base_title(&r.name)) {
                    Some(o) if r.date < o.date => *o = r,
                    Some(_) => {}
                    None => out.push(r),
                }
            }
            out.truncate(POPULAR_MAX);
            out
        }
    }
}

#[derive(Clone)]
pub struct ArtistData {
    pub name: String,
    pub followers: Option<u64>,
    pub cover_url: String,
}

pub struct DeviceRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
}

pub struct Now {
    pub row: TrackRow,
    pub playing: bool,
    pub position_ms: i64,
    pub shuffle: bool,
    /// 0 = off, 1 = context, 2 = track
    pub repeat: i32,
    pub volume: Option<f32>,
    /// Dispositivo ativo segundo o poll (cache do worker).
    pub device_id: Option<String>,
    /// URI do contexto (playlist, album...) ou vazio.
    pub context_uri: String,
}

fn config_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".config").join("godrify")
}

fn client_id() -> Result<String, String> {
    std::fs::read_to_string(config_dir().join("spotify_client_id.txt"))
        .map(|s| s.trim().to_owned())
        .map_err(|e| format!("client id not found: {e}"))
}

/// Cria o cliente; usa o token salvo ou faz o login no navegador (uma vez).
/// Se o token salvo nao tem todos os scopes, o rspotify o descarta e cai no login.
pub fn login() -> Result<AuthCodePkceSpotify, String> {
    let creds = Credentials::new_pkce(&client_id()?);
    let oauth = OAuth {
        redirect_uri: REDIRECT.into(),
        scopes: scopes!(
            "user-read-playback-state",
            "user-modify-playback-state",
            "user-read-currently-playing",
            "user-library-read",
            "user-library-modify",
            "playlist-read-private",
            "playlist-read-collaborative",
            "user-read-recently-played",
            "user-top-read"
        ),
        ..Default::default()
    };
    let config = Config {
        token_cached: true,
        token_refreshing: true,
        cache_path: config_dir().join("token.json"),
        ..Default::default()
    };
    let mut sp = AuthCodePkceSpotify::with_config(creds, oauth, config);

    // Sem refresh_token no cache o rspotify zera o token em silencio; entao exige login novo.
    if let Ok(Some(token)) = sp.read_token_cache(true) {
        if let Some(old_refresh) = token.refresh_token.clone() {
            *sp.token.lock().unwrap() = Some(token);
            if sp.refresh_token().is_ok() {
                // O Spotify costuma omitir o refresh_token na renovacao: guarda o antigo.
                if let Some(t) = sp.token.lock().unwrap().as_mut() {
                    t.refresh_token.get_or_insert(old_refresh);
                }
                let _ = sp.write_token_cache();
                return Ok(sp);
            }
        }
    }
    let url = sp.get_authorize_url(None).map_err(|e| e.to_string())?;
    // ponytail: so imprime a URL (abrir o navegador rouba foco); botao "abrir login" na UI se precisar.
    eprintln!("Open to sign in: {url}");
    let code = wait_for_code()?;
    sp.request_token(&code).map_err(|e| e.to_string())?;
    Ok(sp)
}

fn wait_for_code() -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:8888").map_err(|e| e.to_string())?;
    // Navegadores abrem conexoes vazias (preconnect): ignora ate chegar uma com o code.
    loop {
        let (mut stream, _) = listener.accept().map_err(|e| e.to_string())?;
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let query = req.split_whitespace().nth(1).and_then(|p| p.split_once('?')).map(|x| x.1).unwrap_or("");
        let code = query.split('&').find_map(|kv| kv.strip_prefix("code=")).map(str::to_owned);
        if let Some(code) = code {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\nGodrify connected. You can close this tab.",
            );
            return Ok(code);
        }
    }
}

/// Menor imagem com largura >= `min_w` (senao a maior; sem largura conhecida, a primeira).
fn pick_min(images: impl Iterator<Item = (String, u32)>, min_w: u32) -> String {
    let all: Vec<_> = images.collect();
    all.iter()
        .filter(|(_, w)| *w >= min_w)
        .min_by_key(|(_, w)| *w)
        .or(all.iter().max_by_key(|(_, w)| *w))
        .map(|(u, _)| u.clone())
        .unwrap_or_default()
}

/// Capa pequena (linhas de lista).
pub fn pick_cover(images: impl Iterator<Item = (String, u32)>) -> String {
    pick_min(images, 64)
}

/// Capa de ~300px para cards e cabecalhos (a de 64px fica borrada).
pub fn pick_large(images: impl Iterator<Item = (String, u32)>) -> String {
    pick_min(images, 300)
}

pub fn json_images(v: &serde_json::Value) -> impl Iterator<Item = (String, u32)> + '_ {
    v.as_array().into_iter().flatten().filter_map(|i| Some((i["url"].as_str()?.to_owned(), i["width"].as_u64().unwrap_or(0) as u32)))
}

fn cover_of(images: &[Image]) -> String {
    pick_cover(images.iter().map(|i| (i.url.clone(), i.width.unwrap_or(0))))
}

fn row_from_track(t: FullTrack) -> Option<TrackRow> {
    Some(TrackRow {
        title: t.name,
        artist: t.artists.first()?.name.clone(),
        artist_id: t.artists.first()?.id.as_ref().map(|i| i.id().to_owned()).unwrap_or_default(),
        uri: t.id?.uri(),
        album: t.album.name,
        album_id: t.album.id.map(|i| i.id().to_owned()).unwrap_or_default(),
        duration_ms: t.duration.num_milliseconds().max(0) as u64,
        cover_url: cover_of(&t.album.images),
        date: String::new(),
        added: String::new(),
    })
}

/// Spotify dropped fields rspotify expects, so items often arrive as raw JSON.
fn row_from_json(v: &serde_json::Value) -> Option<TrackRow> {
    let images = json_images(&v["album"]["images"]);
    Some(TrackRow {
        title: v["name"].as_str()?.to_owned(),
        artist: v["artists"][0]["name"].as_str().or_else(|| v["show"]["name"].as_str()).unwrap_or_default().to_owned(),
        uri: v["uri"].as_str().unwrap_or_default().to_owned(),
        artist_id: v["artists"][0]["id"].as_str().unwrap_or_default().to_owned(),
        album: v["album"]["name"].as_str().unwrap_or_default().to_owned(),
        album_id: v["album"]["id"].as_str().unwrap_or_default().to_owned(),
        duration_ms: v["duration_ms"].as_u64().unwrap_or(0),
        cover_url: pick_cover(images),
        date: String::new(),
        added: String::new(),
    })
}

fn row_from_item(item: PlayableItem) -> Option<TrackRow> {
    match item {
        PlayableItem::Track(t) => row_from_track(t),
        PlayableItem::Episode(e) => {
            let imgs = |v: &[Image]| v.iter().map(|i| (i.url.clone(), i.width.unwrap_or(0))).collect();
            Some(podcast::playing_episode_row(&e.id.id(), &e.name, &e.show.name, imgs(&e.images), imgs(&e.show.images), e.duration.num_milliseconds().max(0) as u64))
        }
        PlayableItem::Unknown(v) => row_from_json(&v),
    }
}

/// Uma pagina (50) de musicas curtidas + total.
pub fn liked_page(sp: &AuthCodePkceSpotify, offset: u32) -> Result<(Vec<TrackRow>, u32), String> {
    let page = sp.current_user_saved_tracks_manual(None, Some(50), Some(offset)).map_err(|e| e.to_string())?;
    let rows = page
        .items
        .into_iter()
        .filter_map(|s| row_from_track(s.track).map(|r| TrackRow { added: s.added_at.to_rfc3339(), ..r }))
        .collect();
    Ok((rows, page.total))
}

/// Uma pagina (50) de faixas de uma playlist + total.
/// Se `/playlists/{id}/tracks` der 403 (o Spotify restringe playlists de terceiros), tenta `GET /playlists/{id}`.
pub fn playlist_page(sp: &AuthCodePkceSpotify, id: &str, offset: u32) -> Result<(Vec<TrackRow>, u32), String> {
    let pid = PlaylistId::from_id(id).map_err(|e| e.to_string())?;
    match sp.playlist_items_manual(pid.clone(), None, None, Some(50), Some(offset)) {
        Ok(page) => {
            let rows = page
                .items
                .into_iter()
                .filter_map(|p| {
                    let added = p.added_at.map(|d| d.to_rfc3339()).unwrap_or_default();
                    row_from_item(p.item?).map(|r| TrackRow { added, ..r })
                })
                .collect();
            Ok((rows, page.total))
        }
        Err(e) if e.to_string().contains("403") => playlist_fallback(sp, pid),
        Err(e) => Err(e.to_string()),
    }
}

/// So a primeira pagina embutida na playlist; total = o que veio, para o carregador parar.
fn playlist_fallback(sp: &AuthCodePkceSpotify, pid: PlaylistId<'_>) -> Result<(Vec<TrackRow>, u32), String> {
    const DENIED: &str = "Spotify doesn't let apps read the songs of playlists you don't own or collaborate on";
    // rspotify entra em panico quando a resposta vem sem itens (playlist de terceiros): trata como negado.
    let full = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sp.playlist(pid, None, None)))
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| DENIED.to_owned())?;
    let rows: Vec<TrackRow> = full.items.items.into_iter().filter_map(|p| p.item).filter_map(row_from_item).collect();
    if rows.is_empty() {
        return Err(DENIED.to_owned());
    }
    let total = rows.len() as u32;
    Ok((rows, total))
}

/// Uma pagina (50) das playlists do usuario + total.
pub fn playlists_page(sp: &AuthCodePkceSpotify, offset: u32) -> Result<(Vec<PlaylistRow>, u32), String> {
    let page = sp.current_user_playlists_manual(Some(50), Some(offset)).map_err(|e| e.to_string())?;
    let rows = page
        .items
        .into_iter()
        .map(|p| PlaylistRow {
            id: p.id.id().to_owned(),
            name: p.name,
            owner: p.owner.display_name.unwrap_or_else(|| p.owner.id.id().to_owned()),
            cover_url: pick_large(p.images.iter().map(|i| (i.url.clone(), i.width.unwrap_or(0)))),
            total: p.items.total,
        })
        .collect();
    Ok((rows, page.total))
}

/// Albuns salvos (scope user-library-read). Reusa `PlaylistRow`: owner = artistas, total = faixas.
pub fn saved_albums_page(sp: &AuthCodePkceSpotify, offset: u32) -> Result<(Vec<PlaylistRow>, u32), String> {
    let page = sp.current_user_saved_albums_manual(None, Some(50), Some(offset)).map_err(|e| e.to_string())?;
    let rows = page
        .items
        .into_iter()
        .map(|s| PlaylistRow {
            id: s.album.id.id().to_owned(),
            name: s.album.name,
            owner: s.album.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            cover_url: pick_large(s.album.images.iter().map(|i| (i.url.clone(), i.width.unwrap_or(0)))),
            total: s.album.tracks.total,
        })
        .collect();
    Ok((rows, page.total))
}

/// Shows salvos (scope user-library-read). Reusa `PlaylistRow`: owner = publisher, total = episodios.
pub fn saved_shows_page(sp: &AuthCodePkceSpotify, offset: u32) -> Result<(Vec<PlaylistRow>, u32), String> {
    let v = get_json(sp, "me/shows", &[("limit", "50"), ("offset", &offset.to_string())])?;
    Ok((podcast::saved_shows(&v), v["total"].as_u64().unwrap_or(0) as u32))
}

/// Busca de musicas (10 primeiras: o Spotify limitou o maximo em 10 e limit maior da 400).
pub fn search(sp: &AuthCodePkceSpotify, query: &str) -> Result<Vec<TrackRow>, String> {
    let res = sp
        .search(query, SearchType::Track, None, None, Some(10), Some(0))
        .map_err(|e| e.to_string())?;
    let SearchResult::Tracks(page) = res else { return Ok(Vec::new()) };
    Ok(page.items.into_iter().filter_map(row_from_track).collect())
}

/// Resultado da busca por categoria.
#[derive(Default)]
pub struct SearchData {
    pub tracks: Vec<TrackRow>,
    pub artists: Vec<ArtistRow>,
    pub albums: Vec<AlbumRow>,
    pub playlists: Vec<PlaylistRow>,
}

/// Busca faixas, artistas, albuns e playlists numa unica chamada (10 de cada).
pub fn search_all(sp: &AuthCodePkceSpotify, query: &str) -> Result<SearchData, String> {
    let v = get_json(sp, "search", &[("q", query), ("type", "track,artist,album,playlist"), ("limit", "10")])?;
    Ok(parse_search(&v))
}

fn items_of<'a, T>(v: &'a serde_json::Value, key: &str, f: impl Fn(&'a serde_json::Value) -> Option<T>) -> Vec<T> {
    // A API devolve `null` no lugar de itens indisponiveis (comum em playlists): filter_map os descarta.
    v[key]["items"].as_array().into_iter().flatten().filter_map(f).collect()
}

fn playlist_from_json(p: &serde_json::Value) -> Option<PlaylistRow> {
    Some(PlaylistRow {
        id: p["id"].as_str()?.to_owned(),
        name: p["name"].as_str()?.to_owned(),
        owner: p["owner"]["display_name"].as_str().or_else(|| p["owner"]["id"].as_str()).unwrap_or_default().to_owned(),
        cover_url: pick_large(json_images(&p["images"])),
        total: p["items"]["total"].as_u64().or_else(|| p["tracks"]["total"].as_u64()).unwrap_or(0) as u32,
    })
}

fn parse_search(v: &serde_json::Value) -> SearchData {
    SearchData {
        tracks: items_of(v, "tracks", row_from_json),
        artists: items_of(v, "artists", artist_from_json),
        albums: items_of(v, "albums", album_from_json),
        playlists: items_of(v, "playlists", playlist_from_json),
    }
}

/// Dispositivo do app oficial: o ativo, senao o primeiro computador.
pub fn device_id(sp: &AuthCodePkceSpotify) -> Option<String> {
    let devices = sp.device().ok()?;
    devices
        .iter()
        .find(|d| d.is_active)
        .or_else(|| devices.iter().find(|d| d._type == DeviceType::Computer))
        .and_then(|d| d.id.clone())
}

/// Texto do erro quando nao ha dispositivo ativo (HTTP 404 num comando do player).
pub const NO_DEVICE: &str = "No active Spotify device. Open the Spotify app";

/// Erro de comando do player: 404 vira `NO_DEVICE` (casado pelo codigo de status, nao pelo texto).
fn player_err(e: rspotify::ClientError) -> String {
    match &e {
        rspotify::ClientError::Http(h) if matches!(&**h, rspotify::http::HttpError::StatusCode(r) if r.status() == 404) => NO_DEVICE.to_owned(),
        _ => e.to_string(),
    }
}

/// `spotify:episode:<id>` vira episodio; qualquer outro URI e tratado como faixa.
fn track_id(uri: &str) -> Result<PlayableId<'static>, String> {
    let err = |e: rspotify::model::IdError| e.to_string();
    if uri.starts_with("spotify:episode:") {
        return Ok(PlayableId::Episode(EpisodeId::from_uri(uri).map_err(err)?.into_static()));
    }
    Ok(PlayableId::Track(TrackId::from_uri(uri).map_err(err)?.into_static()))
}

/// Toca uma lista de URIs (max 100) comecando em `start`.
pub fn play_uris(sp: &AuthCodePkceSpotify, dev: Option<&str>, uris: &[String], start: &str) -> Result<(), String> {
    let ids = uris.iter().map(|u| track_id(u)).collect::<Result<Vec<_>, _>>()?;
    let dev = dev.ok_or(NO_DEVICE)?;
    sp.start_uris_playback(ids, Some(dev), Some(Offset::Uri(start.to_owned())), None).map_err(player_err)
}

fn context_id(uri: &str) -> Result<PlayContextId<'static>, String> {
    let err = |e: rspotify::model::IdError| e.to_string();
    if uri.starts_with("spotify:album:") {
        Ok(PlayContextId::Album(AlbumId::from_uri(uri).map_err(err)?.into_static()))
    } else if uri.starts_with("spotify:artist:") {
        Ok(PlayContextId::Artist(ArtistId::from_uri(uri).map_err(err)?.into_static()))
    } else {
        Ok(PlayContextId::Playlist(PlaylistId::from_uri(uri).map_err(err)?.into_static()))
    }
}

/// Toca um contexto (`spotify:playlist|album|artist:id`), opcionalmente a partir de uma faixa.
pub fn play_context(sp: &AuthCodePkceSpotify, dev: Option<&str>, uri: &str, start: Option<&str>) -> Result<(), String> {
    let ctx = context_id(uri)?;
    let dev = dev.ok_or(NO_DEVICE)?;
    let offset = start.map(|u| Offset::Uri(u.to_owned()));
    sp.start_context_playback(ctx, Some(dev), offset, None).map_err(player_err)
}

pub fn play_track(sp: &AuthCodePkceSpotify, dev: Option<&str>, uri: &str) -> Result<(), String> {
    play_uris(sp, dev, &[uri.to_owned()], uri)
}

/// Adiciona uma faixa ao fim da fila do player.
pub fn enqueue(sp: &AuthCodePkceSpotify, dev: Option<&str>, uri: &str) -> Result<(), String> {
    sp.add_item_to_queue(track_id(uri)?, dev).map_err(player_err)
}

/// Tipo de dispositivo como a UI espera (so Computer/Smartphone/Tablet mudam o icone).
fn device_kind(t: &DeviceType) -> &'static str {
    match t {
        DeviceType::Computer => "Computer",
        DeviceType::Smartphone => "Smartphone",
        DeviceType::Tablet => "Tablet",
        _ => "Other",
    }
}

/// Dispositivos Connect disponiveis, o ativo primeiro.
pub fn devices(sp: &AuthCodePkceSpotify) -> Result<Vec<DeviceRow>, String> {
    let mut rows: Vec<DeviceRow> = sp
        .device()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|d| Some(DeviceRow { id: d.id?, name: d.name, kind: device_kind(&d._type).to_owned(), active: d.is_active }))
        .collect();
    rows.sort_by_key(|d| !d.active);
    Ok(rows)
}

/// Passa a reproducao para outro dispositivo, mantendo play/pause como esta.
pub fn transfer(sp: &AuthCodePkceSpotify, id: &str) -> Result<(), String> {
    sp.transfer_playback(id, None).map_err(|e| e.to_string())
}

pub fn toggle(sp: &AuthCodePkceSpotify, dev: Option<&str>, playing: bool) -> Result<(), String> {
    let r = if playing { sp.pause_playback(dev) } else { sp.resume_playback(dev, None) };
    r.map_err(player_err)
}

pub fn skip(sp: &AuthCodePkceSpotify, dev: Option<&str>, forward: bool) -> Result<(), String> {
    let r = if forward { sp.next_track(dev) } else { sp.previous_track(dev) };
    r.map_err(player_err)
}

pub fn seek(sp: &AuthCodePkceSpotify, dev: Option<&str>, ms: i64) -> Result<(), String> {
    sp.seek_track(chrono::Duration::milliseconds(ms), dev).map_err(player_err)
}

pub fn set_volume(sp: &AuthCodePkceSpotify, dev: Option<&str>, pct: u8) -> Result<(), String> {
    sp.volume(pct.min(100), dev).map_err(player_err)
}

pub fn set_shuffle(sp: &AuthCodePkceSpotify, on: bool) -> Result<(), String> {
    sp.shuffle(on, None).map_err(|e| e.to_string())
}

pub fn set_repeat(sp: &AuthCodePkceSpotify, mode: i32) -> Result<(), String> {
    let state = match mode {
        1 => RepeatState::Context,
        2 => RepeatState::Track,
        _ => RepeatState::Off,
    };
    sp.repeat(state, None).map_err(|e| e.to_string())
}

pub fn set_liked(sp: &AuthCodePkceSpotify, uri: &str, like: bool) -> Result<(), String> {
    let id = TrackId::from_uri(uri).map_err(|e| e.to_string())?;
    let id = LibraryId::Track(id);
    let r = if like { sp.library_add([id]) } else { sp.library_remove([id]) };
    r.map_err(|e| e.to_string())
}

pub fn is_liked(sp: &AuthCodePkceSpotify, uri: &str) -> Option<bool> {
    let id = TrackId::from_uri(uri).ok()?;
    sp.library_contains([LibraryId::Track(id)]).ok()?.first().copied()
}

/// Fila "proximas" do player (a faixa atual fica de fora).
pub fn queue(sp: &AuthCodePkceSpotify) -> Result<Vec<TrackRow>, String> {
    let q = sp.current_user_queue().map_err(|e| e.to_string())?;
    Ok(q.queue.into_iter().filter_map(row_from_item).collect())
}

pub fn now_playing(sp: &AuthCodePkceSpotify) -> Option<Now> {
    let ctx = sp.current_playback(None, None::<Vec<_>>).ok()??;
    let row = row_from_item(ctx.item?)?;
    Some(Now {
        row,
        playing: ctx.is_playing,
        position_ms: ctx.progress.map_or(0, |d| d.num_milliseconds()),
        shuffle: ctx.shuffle_state,
        repeat: match ctx.repeat_state {
            RepeatState::Off => 0,
            RepeatState::Context => 1,
            RepeatState::Track => 2,
        },
        volume: ctx.device.volume_percent.map(|v| v as f32 / 100.0),
        device_id: ctx.device.id,
        context_uri: ctx.context.map(|c| c.uri).unwrap_or_default(),
    })
}

/// GET cru da Web API como JSON (os modelos do rspotify quebram quando o Spotify tira campos).
fn get_json(sp: &AuthCodePkceSpotify, path: &str, params: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let params = params.iter().copied().collect();
    let body = sp.api_get(path, &params).map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

/// Total de musicas curtidas (independe da lista aberta).
pub fn liked_total(sp: &AuthCodePkceSpotify) -> Result<u32, String> {
    let page = sp.current_user_saved_tracks_manual(None, Some(1), Some(0)).map_err(|e| e.to_string())?;
    Ok(page.total)
}

/// Ultimas faixas ouvidas, sem repetir a mesma faixa.
pub fn recently_played(sp: &AuthCodePkceSpotify) -> Result<Vec<TrackRow>, String> {
    let v = get_json(sp, "me/player/recently-played", &[("limit", "20")])?;
    let mut rows: Vec<TrackRow> = Vec::new();
    for item in v["items"].as_array().into_iter().flatten() {
        let Some(mut row) = row_from_json(&item["track"]) else { continue };
        row.cover_url = pick_large(json_images(&item["track"]["album"]["images"]));
        if !row.uri.is_empty() && !rows.iter().any(|r| r.uri == row.uri) {
            rows.push(row);
        }
    }
    Ok(rows)
}

/// Historico de reproducao (ate 50), na ordem em que tocou e sem juntar repeticoes.
pub fn recent_history(sp: &AuthCodePkceSpotify, now_s: i64) -> Result<Vec<TrackRow>, String> {
    let v = get_json(sp, "me/player/recently-played", &[("limit", "50")])?;
    let rows = v["items"].as_array().into_iter().flatten().filter_map(|item| {
        let mut row = row_from_json(&item["track"])?;
        row.cover_url = pick_large(json_images(&item["track"]["album"]["images"]));
        row.date = crate::feed::played_ago(item["played_at"].as_str().unwrap_or_default(), now_s);
        (!row.uri.is_empty()).then_some(row)
    });
    // A API manda do mais novo ao mais antigo: ficar com a primeira ocorrencia mantem a mais recente.
    Ok(crate::feed::dedupe_by_key(rows.collect(), |r: &TrackRow| r.uri.as_str()))
}

/// Faixas mais ouvidas no `time_range` (`short_term`, `medium_term` ou `long_term`).
pub fn top_tracks(sp: &AuthCodePkceSpotify, range: &str, limit: u32) -> Result<Vec<TrackRow>, String> {
    let v = get_json(sp, "me/top/tracks", &[("limit", &limit.to_string()), ("time_range", range)])?;
    let rows = v["items"].as_array().into_iter().flatten().filter_map(|t| {
        let mut row = row_from_json(t)?;
        row.cover_url = pick_large(json_images(&t["album"]["images"]));
        (!row.uri.is_empty()).then_some(row)
    });
    Ok(rows.collect())
}

/// Artistas mais ouvidos do usuario no `time_range`.
pub fn top_artists(sp: &AuthCodePkceSpotify, range: &str, limit: u32) -> Result<Vec<ArtistRow>, String> {
    let v = get_json(sp, "me/top/artists", &[("limit", &limit.to_string()), ("time_range", range)])?;
    Ok(v["items"].as_array().into_iter().flatten().filter_map(artist_from_json).collect())
}

fn artist_from_json(a: &serde_json::Value) -> Option<ArtistRow> {
    Some(ArtistRow { id: a["id"].as_str()?.to_owned(), name: a["name"].as_str()?.to_owned(), cover_url: pick_large(json_images(&a["images"])) })
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "2016-03-04" -> "March 4, 2016"; "2016-03" -> "March 2016"; "2016" fica como esta; formato estranho volta intacto.
pub fn long_date(raw: &str) -> String {
    let parts: Vec<&str> = raw.split('-').collect();
    let month = parts.get(1).and_then(|m| m.parse::<usize>().ok()).filter(|m| (1..=12).contains(m)).map(|m| MONTHS[m - 1]);
    match (parts.as_slice(), month) {
        ([y, _, d], Some(m)) => match d.parse::<u32>() {
            Ok(d) => format!("{m} {d}, {y}"),
            Err(_) => raw.to_owned(),
        },
        ([y, _], Some(m)) => format!("{m} {y}"),
        _ => raw.to_owned(),
    }
}

/// "N songs, X min Y sec" (com horas: "N songs, H hr M min").
pub fn songs_duration(count: usize, total_ms: u64) -> String {
    let noun = if count == 1 { "song" } else { "songs" };
    let secs = total_ms / 1000;
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    if h > 0 {
        format!("{count} {noun}, {h} hr {m} min")
    } else {
        format!("{count} {noun}, {m} min {s} sec")
    }
}

/// Linha de copyright como o app oficial: tipo C -> "© texto", P -> "℗ texto" (sem repetir o simbolo que o texto ja traz).
pub fn copyright_line(kind: &str, text: &str) -> Option<String> {
    let symbol = match kind {
        "C" => '©',
        "P" => '℗',
        _ => return None,
    };
    let body = text.trim_start_matches(|c: char| c == '©' || c == '℗' || c.is_whitespace());
    let body = ["(C)", "(P)", "(c)", "(p)"].iter().find_map(|p| body.strip_prefix(p)).unwrap_or(body).trim();
    (!body.is_empty()).then(|| format!("{symbol} {body}"))
}

fn year_of(v: &serde_json::Value) -> String {
    v["release_date"].as_str().unwrap_or_default().chars().take(4).collect()
}

const ALBUM_TRACKS_PAGE: usize = 50;
const ALBUM_MAX_PAGES: usize = 10;

/// Total de faixas do album (`tracks.total`) a partir de uma pagina; 0 se ausente.
pub fn tracks_total(page: &serde_json::Value) -> usize {
    page["total"].as_u64().unwrap_or(0) as usize
}

/// Offset da proxima pagina de faixas, ou None se acabou (`offset` = inicio desta pagina).
pub fn next_track_offset(page: &serde_json::Value, offset: usize) -> Option<usize> {
    let next = offset + page["items"].as_array().map_or(0, Vec::len);
    (next > offset && next < tracks_total(page)).then_some(next)
}

fn album_rows(items: &serde_json::Value, name: &str, artist: &str, id: &str) -> Vec<TrackRow> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(TrackRow {
                title: t["name"].as_str()?.to_owned(),
                artist: t["artists"][0]["name"].as_str().unwrap_or(artist).to_owned(),
                artist_id: t["artists"][0]["id"].as_str().unwrap_or_default().to_owned(),
                uri: t["uri"].as_str()?.to_owned(),
                album: name.to_owned(),
                album_id: id.to_owned(),
                duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
                cover_url: String::new(),
                date: String::new(),
                added: String::new(),
            })
        })
        .collect()
}

/// Album com todas as faixas (a primeira pagina vem em `albums/{id}`; o resto, ate ALBUM_MAX_PAGES paginas de 50).
/// `stale` e consultado antes de cada pagina extra para abortar se a vista mudou.
pub fn album(sp: &AuthCodePkceSpotify, id: &str, stale: impl Fn() -> bool) -> Result<AlbumData, String> {
    let v = get_json(sp, &format!("albums/{id}"), &[])?;
    let (name, artist) = (v["name"].as_str().unwrap_or_default(), v["artists"][0]["name"].as_str().unwrap_or_default());
    let mut rows = album_rows(&v["tracks"]["items"], name, artist, id);
    let total = tracks_total(&v["tracks"]);
    let (mut page, mut offset) = (v["tracks"].clone(), 0);
    for _ in 1..ALBUM_MAX_PAGES {
        let Some(next) = next_track_offset(&page, offset) else { break };
        if stale() {
            break;
        }
        // Pagina extra falhou (ex.: 429): fica com o que ja carregou.
        page = match get_json(sp, &format!("albums/{id}/tracks"), &[("limit", &ALBUM_TRACKS_PAGE.to_string()), ("offset", &next.to_string())]) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("album {id}: page at {next} failed: {e}");
                break;
            }
        };
        rows.extend(album_rows(&page["items"], name, artist, id));
        offset = next;
    }
    let date_long = long_date(v["release_date"].as_str().unwrap_or_default());
    let copyrights = v["copyrights"].as_array().into_iter().flatten().filter_map(|c| copyright_line(c["type"].as_str()?, c["text"].as_str()?)).collect();
    Ok(AlbumData { name: name.to_owned(), artist: artist.to_owned(), year: year_of(&v), date_long, copyrights, cover_url: pick_large(json_images(&v["images"])), rows, total })
}

pub struct ShowData {
    pub name: String,
    pub publisher: String,
    pub description: String,
    pub cover_url: String,
    /// `episodes.total` (pode passar de rows.len() se passar do limite de paginas).
    pub total: usize,
    pub rows: Vec<TrackRow>,
}

/// Show com os episodios (a primeira pagina vem em `shows/{id}`; o resto, ate ALBUM_MAX_PAGES paginas de 50).
/// Mesma regra do album: `stale` aborta e pagina que falha deixa o que ja carregou.
pub fn show(sp: &AuthCodePkceSpotify, id: &str, stale: impl Fn() -> bool) -> Result<ShowData, String> {
    let market = [("market", "from_token")];
    let v = get_json(sp, &format!("shows/{id}"), &market)?;
    let name = v["name"].as_str().unwrap_or_default();
    let mut rows = podcast::episode_rows(&v["episodes"]["items"], name);
    let (mut page, mut offset) = (v["episodes"].clone(), 0);
    for _ in 1..ALBUM_MAX_PAGES {
        let Some(next) = next_track_offset(&page, offset) else { break };
        if stale() {
            break;
        }
        let params = [("market", "from_token"), ("limit", &ALBUM_TRACKS_PAGE.to_string()), ("offset", &next.to_string())];
        page = match get_json(sp, &format!("shows/{id}/episodes"), &params) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("show {id}: page at {next} failed: {e}");
                break;
            }
        };
        rows.extend(podcast::episode_rows(&page["items"], name));
        offset = next;
    }
    Ok(ShowData {
        name: name.to_owned(),
        publisher: v["publisher"].as_str().unwrap_or_default().to_owned(),
        description: v["description"].as_str().unwrap_or_default().to_owned(),
        cover_url: pick_large(json_images(&v["images"])),
        total: tracks_total(&v["episodes"]),
        rows,
    })
}

pub fn artist(sp: &AuthCodePkceSpotify, id: &str) -> Result<ArtistData, String> {
    let v = get_json(sp, &format!("artists/{id}"), &[])?;
    Ok(ArtistData {
        name: v["name"].as_str().unwrap_or_default().to_owned(),
        followers: v["followers"]["total"].as_u64(),
        cover_url: pick_min(json_images(&v["images"]), 640),
    })
}

/// Top 10 do artista; se `top-tracks` for barrado (403 em apps novos), cai na busca `artist:<nome>`.
pub fn artist_top_tracks(sp: &AuthCodePkceSpotify, id: &str, name: &str) -> Vec<TrackRow> {
    let top = get_json(sp, &format!("artists/{id}/top-tracks"), &[("market", "from_token")]).ok();
    let rows: Vec<TrackRow> = top.iter().flat_map(|v| v["tracks"].as_array()).flatten().filter_map(row_from_json).collect();
    if !rows.is_empty() {
        return rows;
    }
    let found = search(sp, &format!("artist:\"{name}\"")).unwrap_or_default();
    let (mine, others): (Vec<_>, Vec<_>) = found.into_iter().partition(|r| r.artist_id == id);
    if mine.is_empty() { others } else { mine }
}

/// Uma chamada por pagina com include_groups=album,single,compilation (sem appears_on).
/// A API recusa limit=50 neste app (400); o maximo aceito e 10, entao pagina ate `PAGES` vezes.
const ALBUM_PAGE: usize = 10;
const ALBUM_PAGES: usize = 6;

pub fn artist_albums(sp: &AuthCodePkceSpotify, id: &str) -> Vec<AlbumRow> {
    albums_of_groups(sp, id, "album,single,compilation", ALBUM_PAGES)
}

const APPEARS_ON_PAGES: usize = 2;

/// "Appears on": so as 20 primeiras (a cauda longa nao compensa as chamadas); pedido so ao escolher o chip.
pub fn artist_appears_on(sp: &AuthCodePkceSpotify, id: &str) -> Vec<AlbumRow> {
    albums_of_groups(sp, id, "appears_on", APPEARS_ON_PAGES)
}

/// Ate `pages` paginas de 10 (limite da API) para os grupos pedidos.
fn albums_of_groups(sp: &AuthCodePkceSpotify, id: &str, groups: &str, pages: usize) -> Vec<AlbumRow> {
    let mut out = Vec::new();
    for page in 0..pages {
        let offset = (page * ALBUM_PAGE).to_string();
        let params = [("include_groups", groups), ("limit", "10"), ("offset", offset.as_str())];
        let Ok(v) = get_json(sp, &format!("artists/{id}/albums"), &params) else { break };
        let items: Vec<AlbumRow> = v["items"].as_array().into_iter().flatten().filter_map(album_from_json).collect();
        out.extend(items);
        // A API pode devolver menos de 10 numa pagina cheia (itens indisponiveis): so `next` vale.
        if !v["next"].is_string() {
            break;
        }
    }
    out
}

fn album_from_json(a: &serde_json::Value) -> Option<AlbumRow> {
    Some(AlbumRow {
        id: a["id"].as_str()?.to_owned(),
        name: a["name"].as_str()?.to_owned(),
        year: year_of(a),
        date: a["release_date"].as_str().unwrap_or_default().to_owned(),
        group: a["album_group"].as_str().or(a["album_type"].as_str()).unwrap_or("album").to_owned(),
        album_type: a["album_type"].as_str().unwrap_or("album").to_owned(),
        tracks: a["total_tracks"].as_u64().unwrap_or(0) as u32,
        cover_url: pick_large(json_images(&a["images"])),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn track_paging_reads_total_and_next_offset() {
        let items: Vec<_> = (0..50).map(|i| json!({"name": format!("t{i}")})).collect();
        let page = json!({"total": 120, "items": items});
        assert_eq!(tracks_total(&page), 120);
        assert_eq!(next_track_offset(&page, 0), Some(50));
        assert_eq!(next_track_offset(&page, 50), Some(100));
        assert_eq!(next_track_offset(&json!({"total": 50, "items": page["items"]}), 0), None);
        assert_eq!(next_track_offset(&json!({"total": 120, "items": []}), 100), None);
        assert_eq!(tracks_total(&json!({})), 0);
    }

    #[test]
    fn parse_search_maps_each_category_and_skips_nulls() {
        let v = json!({
            "tracks": { "items": [{ "name": "Song", "uri": "spotify:track:1", "artists": [{ "name": "A", "id": "a1" }], "album": { "name": "Alb", "id": "b1", "images": [] }, "duration_ms": 1000 }] },
            "artists": { "items": [{ "id": "a1", "name": "A", "images": [{ "url": "u", "width": 640 }] }, null] },
            "albums": { "items": [{ "id": "b1", "name": "Alb", "release_date": "2020-05-01", "album_type": "single", "images": [] }] },
            "playlists": { "items": [null, { "id": "p1", "name": "Mix", "owner": { "id": "o1", "display_name": "Owner" }, "images": [], "items": { "total": 7 } }] }
        });
        let d = parse_search(&v);
        assert_eq!(d.tracks.len(), 1);
        assert_eq!((d.artists.len(), d.artists[0].cover_url.as_str()), (1, "u"));
        assert_eq!((d.albums[0].year.as_str(), d.albums[0].group.as_str()), ("2020", "single"));
        assert_eq!((d.playlists.len(), d.playlists[0].owner.as_str(), d.playlists[0].total), (1, "Owner", 7));
    }

    #[test]
    fn parse_search_tolerates_missing_categories() {
        let d = parse_search(&json!({}));
        assert!(d.tracks.is_empty() && d.artists.is_empty() && d.albums.is_empty() && d.playlists.is_empty());
    }

    fn alb(id: &str, date: &str, group: &str, tracks: u32) -> AlbumRow {
        AlbumRow { id: id.into(), name: id.into(), year: date[..4].into(), date: date.into(), group: group.into(), album_type: group.into(), tracks, cover_url: String::new() }
    }

    fn ids(rows: &[AlbumRow]) -> Vec<&str> {
        rows.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn disco_split_by_group_newest_first() {
        let rows = [alb("a1", "2001-03-01", "album", 10), alb("s1", "2010", "single", 1), alb("a2", "2013-05-17", "album", 13), alb("c1", "2008-01-01", "compilation", 20)];
        assert_eq!(ids(&disco_select(&rows, DiscoFilter::Albums)), ["a2", "a1"]);
        assert_eq!(ids(&disco_select(&rows, DiscoFilter::Singles)), ["s1"]);
        assert_eq!(ids(&disco_select(&rows, DiscoFilter::Compilations)), ["c1"]);
    }

    #[test]
    fn popular_is_latest_then_albums_then_singles_without_dupes_max_10() {
        let rows = [alb("a1", "2001", "album", 10), alb("s_new", "2020", "single", 1), alb("a2", "2013", "album", 13), alb("s_old", "2005", "single", 1)];
        assert_eq!(ids(&disco_select(&rows, DiscoFilter::Popular)), ["s_new", "a2", "a1", "s_old"]);
        let many: Vec<AlbumRow> = (0..30).map(|i| alb(&format!("a{i}"), &format!("{}", 1980 + i), "album", 8)).collect();
        assert_eq!(disco_select(&many, DiscoFilter::Popular).len(), 10);
        assert!(disco_select(&[], DiscoFilter::Popular).is_empty());
    }

    #[test]
    fn popular_dedupes_editions_keeping_original_but_albums_chip_lists_all() {
        let mut ram10 = alb("ram10", "2023-05-12", "album", 13);
        ram10.name = "Random Access Memories (10th Anniversary Edition)".into();
        let mut ram = alb("ram", "2013-05-17", "album", 13);
        ram.name = "Random Access Memories".into();
        let mut drumless = alb("drumless", "2023-11-17", "album", 9);
        drumless.name = "Random Access Memories (Drumless Edition)".into();
        let mut hum = alb("hum", "2005", "single", 1);
        hum.name = "Human After All - Edit".into();
        let mut prefixed = alb("prefixed", "2023-06-01", "album", 13);
        prefixed.name = "Daft Punk | Random Access Memories (Deluxe)".into();
        let rows = [ram10, ram, drumless, hum, prefixed];
        assert_eq!(ids(&disco_select(&rows, DiscoFilter::Popular)), ["ram", "hum"]);
        assert_eq!(disco_select(&rows, DiscoFilter::Albums).len(), 4);
    }

    #[test]
    fn label_marks_ep_and_filter_index_defaults_to_popular() {
        assert_eq!(alb("x", "2020", "single", 5).label(), "EP");
        assert_eq!(alb("x", "2020", "single", 2).label(), "Single");
        assert_eq!(alb("x", "2020", "compilation", 9).label(), "Compilation");
        let mut on = alb("x", "2020", "appears_on", 9);
        assert_eq!(on.label(), "Album");
        on.album_type = "compilation".into();
        assert_eq!(on.label(), "Compilation");
        on.album_type = "single".into();
        on.tracks = 2;
        assert_eq!(on.label(), "Single");
        assert_eq!(DiscoFilter::from_index(2), DiscoFilter::Singles);
        assert_eq!(DiscoFilter::from_index(99), DiscoFilter::Popular);
    }

    #[test]
    fn appears_on_chip_is_separate_and_popular_ignores_it() {
        let rows = [alb("a1", "2001", "album", 10), alb("x1", "2024", "appears_on", 12), alb("x2", "2022", "appears_on", 5)];
        assert_eq!(ids(&disco_select(&rows, DiscoFilter::AppearsOn)), ["x1", "x2"]);
        assert_eq!(ids(&disco_select(&rows, DiscoFilter::Popular)), ["a1"]);
        assert!(disco_select(&rows, DiscoFilter::Albums).iter().all(|r| r.group == "album"));
        assert_eq!(DiscoFilter::from_index(4), DiscoFilter::AppearsOn);
    }

    #[test]
    fn long_date_handles_each_precision() {
        assert_eq!(long_date("2016-03-04"), "March 4, 2016");
        assert_eq!(long_date("1997-05-21"), "May 21, 1997");
        assert_eq!(long_date("2016-03"), "March 2016");
        assert_eq!(long_date("2016"), "2016");
        assert_eq!(long_date(""), "");
        assert_eq!(long_date("2016-13-04"), "2016-13-04");
    }

    #[test]
    fn songs_duration_formats_min_sec_and_hours() {
        assert_eq!(songs_duration(12, 3_210_000), "12 songs, 53 min 30 sec");
        assert_eq!(songs_duration(1, 61_999), "1 song, 1 min 1 sec");
        assert_eq!(songs_duration(30, 3_900_000), "30 songs, 1 hr 5 min");
        assert_eq!(songs_duration(0, 0), "0 songs, 0 min 0 sec");
    }

    #[test]
    fn copyright_line_adds_symbol_once_and_skips_unknown() {
        assert_eq!(copyright_line("C", "2016 XL Recordings").as_deref(), Some("© 2016 XL Recordings"));
        assert_eq!(copyright_line("P", "℗ 2016 XL").as_deref(), Some("℗ 2016 XL"));
        assert_eq!(copyright_line("C", "(C) 1997 Parlophone").as_deref(), Some("© 1997 Parlophone"));
        assert_eq!(copyright_line("X", "2016 A"), None);
        assert_eq!(copyright_line("C", "  "), None);
    }
}
