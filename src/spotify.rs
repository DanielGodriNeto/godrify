//! Camada fina sobre a Web API do Spotify (rspotify, PKCE).
//! O audio toca no app oficial (o librespot foi bloqueado pelo Spotify); aqui so controlamos.
use rspotify::{
    AuthCodePkceSpotify, Config, Credentials, OAuth,
    model::{
        FullTrack, Image, LibraryId, Offset, PlayContextId, PlayableId, PlayableItem, PlaylistId, RepeatState, SearchResult,
        SearchType, TrackId,
    },
    prelude::*,
    scopes,
};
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
    pub duration_ms: u64,
    pub cover_url: String,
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

pub struct Now {
    pub row: TrackRow,
    pub playing: bool,
    pub position_ms: i64,
    pub shuffle: bool,
    /// 0 = off, 1 = context, 2 = track
    pub repeat: i32,
    pub volume: Option<f32>,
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

/// Menor imagem com largura >= 64px (senao a primeira).
fn pick_cover(images: impl Iterator<Item = (String, u32)>) -> String {
    let all: Vec<_> = images.collect();
    all.iter()
        .filter(|(_, w)| *w >= 64)
        .min_by_key(|(_, w)| *w)
        .or(all.first())
        .map(|(u, _)| u.clone())
        .unwrap_or_default()
}

fn cover_of(images: &[Image]) -> String {
    pick_cover(images.iter().map(|i| (i.url.clone(), i.width.unwrap_or(0))))
}

fn row_from_track(t: FullTrack) -> Option<TrackRow> {
    Some(TrackRow {
        title: t.name,
        artist: t.artists.first()?.name.clone(),
        uri: t.id?.uri(),
        album: t.album.name,
        duration_ms: t.duration.num_milliseconds().max(0) as u64,
        cover_url: cover_of(&t.album.images),
    })
}

/// Spotify dropped fields rspotify expects, so items often arrive as raw JSON.
fn row_from_json(v: &serde_json::Value) -> Option<TrackRow> {
    let images = v["album"]["images"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some((i["url"].as_str()?.to_owned(), i["width"].as_u64().unwrap_or(0) as u32)));
    Some(TrackRow {
        title: v["name"].as_str()?.to_owned(),
        artist: v["artists"][0]["name"].as_str().or_else(|| v["show"]["name"].as_str()).unwrap_or_default().to_owned(),
        uri: v["uri"].as_str().unwrap_or_default().to_owned(),
        album: v["album"]["name"].as_str().unwrap_or_default().to_owned(),
        duration_ms: v["duration_ms"].as_u64().unwrap_or(0),
        cover_url: pick_cover(images),
    })
}

fn row_from_item(item: PlayableItem) -> Option<TrackRow> {
    match item {
        PlayableItem::Track(t) => row_from_track(t),
        PlayableItem::Episode(e) => Some(TrackRow { title: e.name, ..Default::default() }),
        PlayableItem::Unknown(v) => row_from_json(&v),
    }
}

/// Uma pagina (50) de musicas curtidas + total.
pub fn liked_page(sp: &AuthCodePkceSpotify, offset: u32) -> Result<(Vec<TrackRow>, u32), String> {
    let page = sp.current_user_saved_tracks_manual(None, Some(50), Some(offset)).map_err(|e| e.to_string())?;
    let rows = page.items.into_iter().filter_map(|s| row_from_track(s.track)).collect();
    Ok((rows, page.total))
}

/// Uma pagina (50) de faixas de uma playlist + total.
/// Se `/playlists/{id}/tracks` der 403 (o Spotify restringe playlists de terceiros), tenta `GET /playlists/{id}`.
pub fn playlist_page(sp: &AuthCodePkceSpotify, id: &str, offset: u32) -> Result<(Vec<TrackRow>, u32), String> {
    let pid = PlaylistId::from_id(id).map_err(|e| e.to_string())?;
    match sp.playlist_items_manual(pid.clone(), None, None, Some(50), Some(offset)) {
        Ok(page) => {
            let rows = page.items.into_iter().filter_map(|p| p.item).filter_map(row_from_item).collect();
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
            cover_url: cover_of(&p.images),
            total: p.items.total,
        })
        .collect();
    Ok((rows, page.total))
}

/// Busca de musicas (10 primeiras: o Spotify limitou o maximo em 10 e limit maior da 400).
pub fn search(sp: &AuthCodePkceSpotify, query: &str) -> Result<Vec<TrackRow>, String> {
    let res = sp
        .search(query, SearchType::Track, None, None, Some(10), Some(0))
        .map_err(|e| e.to_string())?;
    let SearchResult::Tracks(page) = res else { return Ok(Vec::new()) };
    Ok(page.items.into_iter().filter_map(row_from_track).collect())
}

/// Dispositivo do app oficial: o ativo, senao o primeiro computador.
fn device_id(sp: &AuthCodePkceSpotify) -> Option<String> {
    let devices = sp.device().ok()?;
    devices
        .iter()
        .find(|d| d.is_active)
        .or_else(|| devices.iter().find(|d| format!("{:?}", d._type) == "Computer"))
        .and_then(|d| d.id.clone())
}

fn track_id(uri: &str) -> Result<PlayableId<'static>, String> {
    Ok(PlayableId::Track(TrackId::from_uri(uri).map_err(|e| e.to_string())?.into_static()))
}

/// Toca uma lista de URIs (max 100) comecando em `start`.
pub fn play_uris(sp: &AuthCodePkceSpotify, uris: &[String], start: &str) -> Result<(), String> {
    let ids = uris.iter().map(|u| track_id(u)).collect::<Result<Vec<_>, _>>()?;
    let dev = device_id(sp).ok_or("Open the Spotify app first")?;
    sp.start_uris_playback(ids, Some(&dev), Some(Offset::Uri(start.to_owned())), None).map_err(|e| e.to_string())
}

/// Toca uma playlist (opcionalmente a partir de uma faixa).
pub fn play_playlist(sp: &AuthCodePkceSpotify, id: &str, start: Option<&str>) -> Result<(), String> {
    let pid = PlaylistId::from_id(id).map_err(|e| e.to_string())?.into_static();
    let dev = device_id(sp).ok_or("Open the Spotify app first")?;
    let offset = start.map(|u| Offset::Uri(u.to_owned()));
    sp.start_context_playback(PlayContextId::Playlist(pid), Some(&dev), offset, None).map_err(|e| e.to_string())
}

pub fn play_track(sp: &AuthCodePkceSpotify, uri: &str) -> Result<(), String> {
    play_uris(sp, &[uri.to_owned()], uri)
}

pub fn toggle(sp: &AuthCodePkceSpotify, playing: bool) -> Result<(), String> {
    let dev = device_id(sp);
    let r = if playing { sp.pause_playback(dev.as_deref()) } else { sp.resume_playback(dev.as_deref(), None) };
    r.map_err(|e| e.to_string())
}

pub fn skip(sp: &AuthCodePkceSpotify, forward: bool) -> Result<(), String> {
    let dev = device_id(sp);
    let r = if forward { sp.next_track(dev.as_deref()) } else { sp.previous_track(dev.as_deref()) };
    r.map_err(|e| e.to_string())
}

pub fn seek(sp: &AuthCodePkceSpotify, ms: i64) -> Result<(), String> {
    sp.seek_track(chrono::Duration::milliseconds(ms), None).map_err(|e| e.to_string())
}

pub fn set_volume(sp: &AuthCodePkceSpotify, pct: u8) -> Result<(), String> {
    sp.volume(pct.min(100), None).map_err(|e| e.to_string())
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
    })
}

/// GET cru da Web API como JSON (os modelos do rspotify quebram quando o Spotify tira campos).
fn get_json(sp: &AuthCodePkceSpotify, path: &str, limit: &str) -> Result<serde_json::Value, String> {
    let params = std::collections::HashMap::from([("limit", limit)]);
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
    let v = get_json(sp, "me/player/recently-played", "20")?;
    let mut rows: Vec<TrackRow> = Vec::new();
    for item in v["items"].as_array().into_iter().flatten() {
        let Some(row) = row_from_json(&item["track"]) else { continue };
        if !row.uri.is_empty() && !rows.iter().any(|r| r.uri == row.uri) {
            rows.push(row);
        }
    }
    Ok(rows)
}

/// Artistas mais ouvidos do usuario.
pub fn top_artists(sp: &AuthCodePkceSpotify) -> Result<Vec<ArtistRow>, String> {
    let v = get_json(sp, "me/top/artists", "20")?;
    let rows = v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let images = a["images"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| Some((i["url"].as_str()?.to_owned(), i["width"].as_u64().unwrap_or(0) as u32)));
            Some(ArtistRow { id: a["id"].as_str()?.to_owned(), name: a["name"].as_str()?.to_owned(), cover_url: pick_cover(images) })
        })
        .collect();
    Ok(rows)
}
