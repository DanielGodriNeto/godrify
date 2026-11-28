mod covers;
mod titlebar;
mod spotify;

use covers::Covers;
use slint::{Image, Model, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

slint::include_modules!();

/// Depois de uma acao do usuario o poll nao sobrescreve os controles por um instante
/// (o Spotify demora a refletir a mudanca e a barra daria um pulo).
static HOLD_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
fn hold() {
    HOLD_UNTIL_MS.store(now_ms() + 2000, Ordering::Relaxed);
}
fn held() -> bool {
    now_ms() < HOLD_UNTIL_MS.load(Ordering::Relaxed)
}

/// Cada troca de lista incrementa; paginas de uma carga antiga sao descartadas.
/// Painel da fila aberto: so entao o worker busca a fila.
static QUEUE_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static LOAD_GEN: AtomicU64 = AtomicU64::new(1);

/// Maximo de URIs por chamada de play da Web API.
const MAX_URIS: usize = 100;

/// Itens que carregam uma capa baixada depois (url -> imagem).
trait Covered: Clone + 'static {
    fn cover_url(&self) -> &str;
    fn set_cover(&mut self, img: Image);
}
macro_rules! covered {
    ($($t:ty),*) => {$(
        impl Covered for $t {
            fn cover_url(&self) -> &str { self.cover_url.as_str() }
            fn set_cover(&mut self, img: Image) { self.cover = img; }
        }
    )*};
}
covered!(TrackItem, PlaylistItem, CardItem);

/// Modelo + indice url -> linhas, para cada capa que chega tocar so as linhas dela.
struct Indexed<T: Covered> {
    model: Rc<VecModel<T>>,
    rows: RefCell<HashMap<String, Vec<usize>>>,
}
impl<T: Covered> Default for Indexed<T> {
    fn default() -> Self {
        Self { model: Rc::default(), rows: RefCell::default() }
    }
}
impl<T: Covered> Indexed<T> {
    fn index(&self, base: usize, items: &[T]) {
        let mut rows = self.rows.borrow_mut();
        for (i, it) in items.iter().enumerate().filter(|(_, it)| !it.cover_url().is_empty()) {
            rows.entry(it.cover_url().to_owned()).or_default().push(base + i);
        }
    }
    fn extend(&self, items: Vec<T>) {
        self.index(self.model.row_count(), &items);
        self.model.extend(items);
    }
    fn reset(&self, items: Vec<T>) {
        self.rows.borrow_mut().clear();
        self.index(0, &items);
        self.model.set_vec(items);
    }
    fn apply(&self, url: &str, img: &Image) {
        let rows = self.rows.borrow();
        for &i in rows.get(url).into_iter().flatten() {
            if let Some(mut row) = self.model.row_data(i) {
                row.set_cover(img.clone());
                self.model.set_row_data(i, row);
            }
        }
    }
}

thread_local! {
    static TRACKS: Indexed<TrackItem> = Indexed::default();
    static QUEUE: Indexed<TrackItem> = Indexed::default();
    static PLAYLISTS: Indexed<PlaylistItem> = Indexed::default();
    static SHORTCUTS: Indexed<CardItem> = Indexed::default();
    static RECENT: Indexed<CardItem> = Indexed::default();
    static PLAYLIST_CARDS: Indexed<CardItem> = Indexed::default();
    static ARTISTS: Indexed<CardItem> = Indexed::default();
    static SHELVES: Rc<VecModel<Shelf>> = Rc::default();
    /// (posicao em ms no ultimo poll, instante do poll se estiver tocando) para interpolar a barra.
    static POS_CLOCK: Cell<(i32, Option<Instant>)> = const { Cell::new((0, None)) };
}

fn main() -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
    app.set_status("Connecting to Spotify...".into());
    app.set_volume(0.5);
    app.set_tracks(ModelRc::from(TRACKS.with(|m| m.model.clone())));
    app.set_queue(ModelRc::from(QUEUE.with(|m| m.model.clone())));
    app.set_playlists(ModelRc::from(PLAYLISTS.with(|m| m.model.clone())));
    app.set_shortcuts(ModelRc::from(SHORTCUTS.with(|m| m.model.clone())));
    app.set_shelves(ModelRc::from(SHELVES.with(Rc::clone)));
    app.set_greeting(greeting().into());
    refresh_home();

    let weak = app.as_weak();
    let covers = Covers::start({
        let weak = weak.clone();
        move |url, buf| {
            let _ = weak.upgrade_in_event_loop(move |app| apply_cover(&app, &url, Image::from_rgba8(buf)));
        }
    });

    // Callbacks da UI so enviam comandos; o trabalho de rede roda em outra thread.
    let t = tx.clone();
    app.on_play_track(move |uri| { let _ = t.send(Cmd::Play(uri.to_string())); });
    let t = tx.clone();
    app.on_play_playlist(move |id| { let _ = t.send(Cmd::PlayContext(id.to_string(), None)); });
    let t = tx.clone();
    app.on_toggle(move || { let _ = t.send(Cmd::Toggle); });
    let t = tx.clone();
    app.on_next(move || { let _ = t.send(Cmd::Skip(true)); });
    let t = tx.clone();
    app.on_previous(move || { let _ = t.send(Cmd::Skip(false)); });
    let t = tx.clone();
    app.on_search(move |q| { let _ = t.send(Cmd::Search(q.to_string())); });
    let t = tx.clone();
    app.on_queue_toggled(move |open| {
        QUEUE_OPEN.store(open, Ordering::Relaxed);
        if open { let _ = t.send(Cmd::Queue); }
    });
    wire_controls(&app, &tx);
    wire_lists(&app, &tx);
    let _ = tx.send(Cmd::Load("liked".into(), LOAD_GEN.load(Ordering::Relaxed)));

    let tick = Timer::default();
    let w = weak.clone();
    tick.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        let Some(app) = w.upgrade() else { return };
        let (base, since) = POS_CLOCK.get();
        let Some(since) = since else { return };
        let pos = base.saturating_add(since.elapsed().as_millis() as i32);
        let dur = app.get_duration_ms();
        app.set_position_ms(if dur > 0 { pos.min(dur) } else { pos });
    });

    thread::spawn(move || worker(weak, rx, covers));
    titlebar::darken(app.window());
    app.run()
}

/// Seek, volume, shuffle, repeat e like: atualiza a UI na hora e manda o comando.
fn wire_controls(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let (w, t) = (app.as_weak(), tx.clone());
    app.on_seek(move |ms| {
        hold();
        POS_CLOCK.with(|c| c.set((ms, c.get().1.map(|_| Instant::now()))));
        if let Some(app) = w.upgrade() { app.set_position_ms(ms); }
        let _ = t.send(Cmd::Seek(ms as i64));
    });

    let (w, t) = (app.as_weak(), tx.clone());
    let debounce = Timer::default();
    app.on_set_volume(move |v| {
        hold();
        if let Some(app) = w.upgrade() { app.set_volume(v); }
        let t = t.clone();
        debounce.start(TimerMode::SingleShot, Duration::from_millis(150), move || {
            let _ = t.send(Cmd::Volume((v * 100.0).round() as u8));
        });
    });

    let (w, t) = (app.as_weak(), tx.clone());
    app.on_toggle_shuffle(move || {
        let Some(app) = w.upgrade() else { return };
        hold();
        let on = !app.get_shuffle();
        app.set_shuffle(on);
        let _ = t.send(Cmd::Shuffle(on));
    });

    let (w, t) = (app.as_weak(), tx.clone());
    app.on_cycle_repeat(move || {
        let Some(app) = w.upgrade() else { return };
        hold();
        let mode = (app.get_repeat_mode() + 1) % 3;
        app.set_repeat_mode(mode);
        let _ = t.send(Cmd::Repeat(mode));
    });

    let (w, t) = (app.as_weak(), tx.clone());
    app.on_toggle_like(move || {
        let Some(app) = w.upgrade() else { return };
        let uri = app.get_playing_uri().to_string();
        if uri.is_empty() { return; }
        hold();
        let like = !app.get_now_liked();
        app.set_now_liked(like);
        let _ = t.send(Cmd::Like(uri, like));
    });
}

/// Troca de lista, play na lista (com contexto) e play-all.
fn wire_lists(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let (w, t) = (app.as_weak(), tx.clone());
    app.on_select_source(move |id| {
        let Some(app) = w.upgrade() else { return };
        let epoch = LOAD_GEN.fetch_add(1, Ordering::Relaxed) + 1;
        TRACKS.with(|m| m.reset(Vec::new()));
        app.set_status("Loading...".into());
        app.set_list_cover(Image::default());
        app.set_list_cover_url("".into());
        if id == "liked" {
            app.set_list_title("Liked Songs".into());
            app.set_list_count(app.get_liked_count());
        } else if let Some(p) = PLAYLISTS.with(|m| m.model.iter().find(|p| p.id == id)) {
            app.set_list_title(p.name);
            app.set_list_count(p.total);
            app.set_list_cover(p.cover);
            app.set_list_cover_url(p.cover_url);
        }
        let _ = t.send(Cmd::Load(id.to_string(), epoch));
    });

    let (w, t) = (app.as_weak(), tx.clone());
    app.on_play_from_list(move |uri| {
        let Some(app) = w.upgrade() else { return };
        let id = app.get_selected_id().to_string();
        let cmd = if id == "liked" { liked_window(Some(uri.as_str())) } else { Some(Cmd::PlayContext(id, Some(uri.to_string()))) };
        if let Some(cmd) = cmd { let _ = t.send(cmd); }
    });

    let (w, t) = (app.as_weak(), tx.clone());
    app.on_play_all(move || {
        let Some(app) = w.upgrade() else { return };
        let id = app.get_selected_id().to_string();
        let cmd = if id == "liked" { liked_window(None) } else { Some(Cmd::PlayContext(id, None)) };
        if let Some(cmd) = cmd { let _ = t.send(cmd); }
    });
}

/// Liked Songs nao tem contexto na API: manda ate 100 faixas da lista carregada, a partir de `from`.
/// ponytail: depois dessas 100 o player para; paginar a fila (add_item_to_queue) se isso incomodar.
fn liked_window(from: Option<&str>) -> Option<Cmd> {
    TRACKS.with(|m| {
        let uris: Vec<String> = m.model.iter().map(|t| t.uri.to_string()).collect();
        let idx = from.and_then(|u| uris.iter().position(|x| x == u)).unwrap_or(0);
        let begin = idx.saturating_sub(10);
        let window = uris[begin..(begin + MAX_URIS).min(uris.len())].to_vec();
        let start = uris.get(idx)?.clone();
        Some(Cmd::PlayUris(window, start))
    })
}

enum Cmd {
    Load(String, u64),
    PlayUris(Vec<String>, String),
    PlayContext(String, Option<String>),
    Play(String),
    Toggle,
    Skip(bool),
    Search(String),
    Seek(i64),
    Volume(u8),
    Shuffle(bool),
    Repeat(i32),
    Like(String, bool),
    Queue,
}

fn worker(ui: slint::Weak<App>, rx: std::sync::mpsc::Receiver<Cmd>, covers: Covers) {
    let sp = match spotify::login() {
        Ok(sp) => Arc::new(sp),
        Err(e) => return set_status(&ui, format!("Login failed: {e}")),
    };
    {
        let (sp, ui, covers) = (sp.clone(), ui.clone(), covers.clone());
        thread::spawn(move || load_playlists(&sp, &ui, &covers));
    }
    {
        let (sp, ui, covers) = (sp.clone(), ui.clone(), covers.clone());
        thread::spawn(move || load_home(&sp, &ui, &covers));
    }
    {
        let (sp, ui) = (sp.clone(), ui.clone());
        thread::spawn(move || {
            if let Ok(total) = spotify::liked_total(&sp) {
                let _ = ui.upgrade_in_event_loop(move |app| app.set_liked_count(total as i32));
            }
        });
    }

    let mut playing = false;
    let mut last_uri = String::new();
    let mut liked = false;
    loop {
        // Espera um comando por 1 s; se nao vier, so atualiza o "tocando agora".
        if let Ok(cmd) = rx.recv_timeout(Duration::from_secs(1)) {
            let r = match cmd {
                Cmd::Load(id, epoch) => {
                    let (sp, ui, covers) = (sp.clone(), ui.clone(), covers.clone());
                    thread::spawn(move || load_tracks(&sp, &ui, &covers, &id, epoch));
                    Ok(())
                }
                Cmd::PlayUris(uris, start) => spotify::play_uris(&sp, &uris, &start),
                Cmd::PlayContext(id, start) => spotify::play_playlist(&sp, &id, start.as_deref()),
                Cmd::Play(uri) => spotify::play_track(&sp, &uri),
                Cmd::Toggle => spotify::toggle(&sp, playing),
                Cmd::Skip(f) => spotify::skip(&sp, f),
                Cmd::Search(q) => {
                    run_search(&sp, &ui, q);
                    Ok(())
                }
                Cmd::Seek(ms) => spotify::seek(&sp, ms),
                Cmd::Volume(p) => spotify::set_volume(&sp, p),
                Cmd::Shuffle(on) => spotify::set_shuffle(&sp, on),
                Cmd::Repeat(m) => spotify::set_repeat(&sp, m),
                Cmd::Queue => {
                    load_queue(&sp, &ui, &covers);
                    Ok(())
                }
                Cmd::Like(uri, like) => {
                    let r = spotify::set_liked(&sp, &uri, like);
                    if r.is_ok() && uri == last_uri { liked = like; }
                    r
                }
            };
            if let Err(e) = r {
                set_status(&ui, e);
            }
            thread::sleep(Duration::from_millis(300));
        }
        if let Some(now) = spotify::now_playing(&sp) {
            playing = now.playing;
            if now.row.uri != last_uri {
                last_uri = now.row.uri.clone();
                liked = spotify::is_liked(&sp, &last_uri).unwrap_or(false);
                if QUEUE_OPEN.load(Ordering::Relaxed) { load_queue(&sp, &ui, &covers); }
            }
            let covers = covers.clone();
            let _ = ui.upgrade_in_event_loop(move |app| apply_now(&app, now, liked, &covers));
        }
    }
}

fn load_queue(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers) {
    let rows = match spotify::queue(sp) {
        Ok(r) => r,
        Err(e) => return set_status(ui, format!("Couldn't load queue: {e}")),
    };
    for r in &rows {
        covers.request(&r.cover_url);
    }
    let _ = ui.upgrade_in_event_loop(move |_| QUEUE.with(|m| m.reset(to_items(rows, false))));
}

fn apply_now(app: &App, now: spotify::Now, liked: bool, covers: &Covers) {
    let dur = now.row.duration_ms as i32;
    app.set_now_title(now.row.title.into());
    app.set_now_artist(now.row.artist.into());
    app.set_playing(now.playing);
    app.set_duration_ms(dur);
    app.set_playing_uri(now.row.uri.into());
    if !held() {
        let pos = now.position_ms as i32;
        POS_CLOCK.set((pos, now.playing.then(Instant::now)));
        app.set_position_ms(pos);
        app.set_shuffle(now.shuffle);
        app.set_repeat_mode(now.repeat);
        app.set_now_liked(liked);
        if let Some(v) = now.volume { app.set_volume(v); }
    }
    if app.get_now_cover_url() != now.row.cover_url.as_str() {
        app.set_now_cover_url(now.row.cover_url.as_str().into());
        app.set_now_cover(Image::default());
        covers.request(&now.row.cover_url);
    }
}

fn apply_cover(app: &App, url: &str, img: Image) {
    if app.get_now_cover_url() == url {
        app.set_now_cover(img.clone());
    }
    if app.get_list_cover_url() == url {
        app.set_list_cover(img.clone());
    }
    TRACKS.with(|m| m.apply(url, &img));
    QUEUE.with(|m| m.apply(url, &img));
    PLAYLISTS.with(|m| m.apply(url, &img));
    SHORTCUTS.with(|m| m.apply(url, &img));
    RECENT.with(|m| m.apply(url, &img));
    PLAYLIST_CARDS.with(|m| m.apply(url, &img));
    ARTISTS.with(|m| m.apply(url, &img));
}

/// Carrega todas as paginas da lista (50 por vez) e vai anexando na UI.
fn load_tracks(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, id: &str, epoch: u64) {
    let mut offset = 0;
    loop {
        if LOAD_GEN.load(Ordering::Relaxed) != epoch {
            return;
        }
        let page = if id == "liked" { spotify::liked_page(sp, offset) } else { spotify::playlist_page(sp, id, offset) };
        let (rows, total) = match page {
            Ok(p) => p,
            Err(e) => return set_status(ui, format!("Couldn't load songs: {e}")),
        };
        let urls: HashSet<String> = rows.iter().map(|r| r.cover_url.clone()).filter(|u| !u.is_empty()).collect();
        let (first, liked) = (offset == 0, id == "liked");
        let _ = ui.upgrade_in_event_loop(move |app| {
            if LOAD_GEN.load(Ordering::Relaxed) != epoch {
                return;
            }
            TRACKS.with(|m| m.extend(to_items(rows, liked)));
            if first {
                app.set_status("".into());
                app.set_list_count(total as i32);
                if liked { app.set_liked_count(total as i32); }
            }
        });
        // Capas de todas as paginas (o cache deduplica; 3 threads baixam).
        for u in &urls {
            covers.request(u);
        }
        offset += 50;
        if offset >= total {
            return;
        }
    }
}

fn load_playlists(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers) {
    let mut offset = 0;
    loop {
        let (rows, total) = match spotify::playlists_page(sp, offset) {
            Ok(p) => p,
            Err(e) => return set_status(ui, format!("Couldn't load playlists: {e}")),
        };
        for p in &rows {
            covers.request(&p.cover_url);
        }
        let _ = ui.upgrade_in_event_loop(move |_| {
            let items: Vec<PlaylistItem> = rows.into_iter().map(playlist_item).collect();
            PLAYLIST_CARDS.with(|m| m.extend(items.iter().map(playlist_card).collect()));
            PLAYLISTS.with(|m| m.extend(items));
            refresh_home();
        });
        offset += 50;
        if offset >= total {
            return;
        }
    }
}

fn mmss(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}

fn to_items(rows: Vec<spotify::TrackRow>, liked: bool) -> Vec<TrackItem> {
    rows.into_iter()
        .map(|r| TrackItem {
            title: r.title.into(),
            artist: r.artist.into(),
            uri: r.uri.into(),
            album: r.album.into(),
            duration: mmss(r.duration_ms).into(),
            liked,
            cover_url: r.cover_url.into(),
            ..Default::default()
        })
        .collect()
}

fn run_search(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, query: String) {
    let q = query.trim().to_owned();
    if q.is_empty() {
        let _ = ui.upgrade_in_event_loop(|app| {
            app.set_search_results(ModelRc::from(Rc::new(VecModel::<TrackItem>::default())));
            app.set_search_status("".into());
        });
        return;
    }
    let result = spotify::search(sp, &q);
    let _ = ui.upgrade_in_event_loop(move |app| {
        // Ignora resposta velha se o usuario ja digitou outra coisa.
        if app.get_search_query().trim() != q {
            return;
        }
        let (items, msg) = match result {
            Ok(rows) if rows.is_empty() => (Vec::new(), format!("No results found for \"{q}\"")),
            Ok(rows) => (to_items(rows, false), String::new()),
            Err(e) => (Vec::new(), format!("Search failed: {e}")),
        };
        app.set_search_results(ModelRc::from(Rc::new(VecModel::from(items))));
        app.set_search_status(msg.into());
    });
}

fn set_status(ui: &slint::Weak<App>, msg: String) {
    let _ = ui.upgrade_in_event_loop(move |app| app.set_status(msg.into()));
}

fn playlist_item(p: spotify::PlaylistRow) -> PlaylistItem {
    PlaylistItem {
        id: p.id.into(),
        name: p.name.into(),
        subtitle: format!("Playlist \u{2022} {}", p.owner).into(),
        cover_url: p.cover_url.into(),
        total: p.total as i32,
        ..Default::default()
    }
}

fn playlist_card(p: &PlaylistItem) -> CardItem {
    CardItem {
        id: p.id.clone(),
        kind: "playlist".into(),
        title: p.name.clone(),
        subtitle: p.subtitle.clone(),
        cover_url: p.cover_url.clone(),
        ..Default::default()
    }
}

/// Atalhos (Liked Songs + 7 primeiras playlists) e prateleiras que tem conteudo.
fn refresh_home() {
    let liked = CardItem { id: "liked".into(), kind: "liked".into(), title: "Liked Songs".into(), subtitle: "Playlist".into(), ..Default::default() };
    let first = PLAYLIST_CARDS.with(|m| m.model.iter().take(7).collect::<Vec<_>>());
    SHORTCUTS.with(|m| m.reset(std::iter::once(liked).chain(first).collect()));
    let shelf = |title: &str, ix: &'static std::thread::LocalKey<Indexed<CardItem>>| {
        ix.with(|m| (m.model.row_count() > 0).then(|| Shelf { title: title.into(), items: ModelRc::from(m.model.clone()) }))
    };
    let shelves = [shelf("Recently played", &RECENT), shelf("Your playlists", &PLAYLIST_CARDS), shelf("Your top artists", &ARTISTS)];
    SHELVES.with(|m| m.set_vec(shelves.into_iter().flatten().collect::<Vec<_>>()));
}

/// Prateleiras que vem da Web API; se um endpoint falhar (403/restrito) a prateleira some.
fn load_home(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers) {
    let recent = spotify::recently_played(sp).unwrap_or_default();
    let artists = spotify::top_artists(sp).unwrap_or_default();
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |_| {
        let tracks = recent.iter().map(|r| CardItem {
            id: r.uri.as_str().into(),
            kind: "track".into(),
            title: r.title.as_str().into(),
            subtitle: r.artist.as_str().into(),
            cover_url: r.cover_url.as_str().into(),
            ..Default::default()
        });
        RECENT.with(|m| m.reset(tracks.collect()));
        let people = artists.iter().map(|a| CardItem {
            id: a.id.as_str().into(),
            kind: "artist".into(),
            title: a.name.as_str().into(),
            subtitle: "Artist".into(),
            cover_url: a.cover_url.as_str().into(),
            ..Default::default()
        });
        ARTISTS.with(|m| m.reset(people.collect()));
        refresh_home();
        recent.iter().map(|r| &r.cover_url).chain(artists.iter().map(|a| &a.cover_url)).for_each(|u| covers.request(u));
    });
}

/// Hora local (Windows); em outros sistemas cai para UTC.
fn local_hour() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
        let mut t = SYSTEMTIME { wYear: 0, wMonth: 0, wDayOfWeek: 0, wDay: 0, wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
        // SAFETY: `t` e um SYSTEMTIME valido que a API preenche.
        unsafe { GetLocalTime(&mut t) };
        u64::from(t.wHour)
    }
    #[cfg(not(windows))]
    {
        now_ms() / 3_600_000 % 24
    }
}

fn greeting() -> &'static str {
    match local_hour() {
        0..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    }
}
