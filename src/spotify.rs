//! Camada fina sobre a Web API do Spotify (rspotify, PKCE).
//! O audio toca no app oficial (o librespot foi bloqueado pelo Spotify); aqui so controlamos.
use rspotify::{
    AuthCodePkceSpotify, Config, Credentials, OAuth,
    model::{PlayableId, PlayableItem, SearchResult, SearchType, TrackId},
    prelude::*,
    scopes,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
};

const REDIRECT: &str = "http://127.0.0.1:8888/callback";

pub struct TrackRow {
    pub title: String,
    pub artist: String,
    pub uri: String,
}

pub struct Now {
    pub title: String,
    pub artist: String,
    pub playing: bool,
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
pub fn login() -> Result<AuthCodePkceSpotify, String> {
    let creds = Credentials::new_pkce(&client_id()?);
    let oauth = OAuth {
        redirect_uri: REDIRECT.into(),
        scopes: scopes!(
            "user-read-playback-state",
            "user-modify-playback-state",
            "user-read-currently-playing",
            "user-library-read",
            "playlist-read-private"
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

/// Musicas curtidas (primeiras 50).
pub fn liked_tracks(sp: &AuthCodePkceSpotify) -> Result<Vec<TrackRow>, String> {
    let page = sp
        .current_user_saved_tracks_manual(None, Some(50), Some(0))
        .map_err(|e| e.to_string())?;
    Ok(page
        .items
        .into_iter()
        .filter_map(|s| {
            let t = s.track;
            Some(TrackRow {
                title: t.name,
                artist: t.artists.first()?.name.clone(),
                uri: t.id?.uri(),
            })
        })
        .collect())
}

/// Busca de musicas (10 primeiras: o Spotify limitou o maximo em 10 e limit maior da 400).
pub fn search(sp: &AuthCodePkceSpotify, query: &str) -> Result<Vec<TrackRow>, String> {
    let res = sp
        .search(query, SearchType::Track, None, None, Some(10), Some(0))
        .map_err(|e| e.to_string())?;
    let SearchResult::Tracks(page) = res else { return Ok(Vec::new()) };
    Ok(page
        .items
        .into_iter()
        .filter_map(|t| {
            Some(TrackRow { title: t.name, artist: t.artists.first()?.name.clone(), uri: t.id?.uri() })
        })
        .collect())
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

pub fn play_track(sp: &AuthCodePkceSpotify, uri: &str) -> Result<(), String> {
    let id = TrackId::from_uri(uri).map_err(|e| e.to_string())?;
    let dev = device_id(sp).ok_or("Open the Spotify app first")?;
    sp.start_uris_playback([PlayableId::Track(id)], Some(&dev), None, None)
        .map_err(|e| e.to_string())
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

pub fn now_playing(sp: &AuthCodePkceSpotify) -> Option<Now> {
    let ctx = sp.current_playback(None, None::<Vec<_>>).ok()??;
    let (title, artist) = match ctx.item? {
        PlayableItem::Track(t) => (t.name, t.artists.first().map(|a| a.name.clone()).unwrap_or_default()),
        PlayableItem::Episode(e) => (e.name, String::new()),
        // Spotify dropped fields rspotify expects, so items often arrive as raw JSON.
        PlayableItem::Unknown(v) => {
            let name = v["name"].as_str()?.to_owned();
            let artist = v["artists"][0]["name"].as_str().or_else(|| v["show"]["name"].as_str());
            (name, artist.unwrap_or_default().to_owned())
        }
    };
    Some(Now { title, artist, playing: ctx.is_playing })
}
