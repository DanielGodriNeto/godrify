mod covers;
mod feed;
mod grid;
mod header;
mod library;
mod listsort;
mod podcast;
mod search;
mod titlebar;
mod spotify;
mod volume;

use covers::Covers;
use slint::{Color, Image, Model, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::RecvTimeoutError,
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

/// Now playing view aberta: o worker busca fila e artista da faixa.
static NPV_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Painel da fila aberto: so entao o worker busca a fila.
static QUEUE_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Cada troca de lista incrementa; paginas de uma carga antiga sao descartadas.
static LOAD_GEN: AtomicU64 = AtomicU64::new(1);

/// Cor do cabecalho enquanto a capa nao chegou.
const NEUTRAL: Color = Color::from_rgb_u8(64, 64, 64);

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
    /// Playlists + albuns salvos, sem filtro; PLAYLISTS (a lista da sidebar) e a visao filtrada disto.
    static LIBRARY: RefCell<Vec<PlaylistItem>> = const { RefCell::new(Vec::new()) };
    static SHORTCUTS: Indexed<CardItem> = Indexed::default();
    static RECENT: Indexed<CardItem> = Indexed::default();
    static PLAYLIST_CARDS: Indexed<CardItem> = Indexed::default();
    static ARTISTS: Indexed<CardItem> = Indexed::default();
    static TOP_TRACKS: Indexed<CardItem> = Indexed::default();
    /// Grade completa dos artistas mais ouvidos ("Show all"); a prateleira da Home usa ARTISTS.
    static TOP_ARTISTS: Indexed<CardItem> = Indexed::default();
    static POPULAR: Indexed<TrackItem> = Indexed::default();
    static DISCO: Indexed<CardItem> = Indexed::default();
    /// Todos os lancamentos do artista aberto; DISCO e o recorte do chip escolhido.
    static DISCO_ALL: RefCell<Vec<spotify::AlbumRow>> = const { RefCell::new(Vec::new()) };
    /// "Appears on" do artista aberto ja pedido (cache da pagina: trocar de chip nao busca de novo).
    static APPEARS_REQUESTED: Cell<bool> = const { Cell::new(false) };
    static FOUND_ARTISTS: Indexed<CardItem> = Indexed::default();
    static FOUND_ALBUMS: Indexed<CardItem> = Indexed::default();
    static FOUND_PLAYLISTS: Indexed<CardItem> = Indexed::default();
    static SEARCH_SHELVES: Rc<VecModel<Shelf>> = Rc::default();
    /// Top result da busca (0 ou 1 card) e grade de buscas recentes.
    static TOP: Indexed<CardItem> = Indexed::default();
    static RECENT_SEARCHES: Indexed<CardItem> = Indexed::default();
    static RECENT_LIST: RefCell<Vec<search::Recent>> = const { RefCell::new(Vec::new()) };
    /// Cor de destaque de cada capa ja decodificada (url -> cor), para os cabecalhos.
    /// Mini player: criado no primeiro clique do botao, depois so mostrado/escondido.
    static MINI: RefCell<Option<MiniPlayer>> = const { RefCell::new(None) };
    static COLORS: RefCell<HashMap<String, Color>> = RefCell::default();
    static HISTORY: RefCell<History> = RefCell::new(History { pages: vec![("home".into(), String::new())], pos: 0 });
    /// URI do contexto da lista aberta (`liked` = Liked Songs, que nao tem contexto na API).
    static CONTEXT: RefCell<String> = RefCell::default();
    static SHELVES: Rc<VecModel<Shelf>> = Rc::default();
    /// Itens do menu de contexto aberto e a faixa a que ele se refere.
    static MENU: Rc<VecModel<MenuEntry>> = Rc::default();
    static MENU_TARGET: RefCell<Option<TrackItem>> = const { RefCell::new(None) };
    static DEVICES: Rc<VecModel<DeviceItem>> = Rc::default();
    /// (posicao em ms no ultimo poll, instante do poll se estiver tocando) para interpolar a barra.
    static POS_CLOCK: Cell<(i32, Option<Instant>)> = const { Cell::new((0, None)) };
    /// Faixas da lista aberta na ordem da API; TRACKS (o que a UI mostra) e a visao ordenada/filtrada disto.
    static ALL_TRACKS: RefCell<Vec<TrackItem>> = const { RefCell::new(Vec::new()) };
    /// Ha ordenacao ou filtro ativo: a ordem mostrada nao e a do contexto, entao tocar manda os URIs mostrados.
    static VIEW_MODIFIED: Cell<bool> = const { Cell::new(false) };
}

/// (view, id): "library" usa o id da playlist, "album"/"artist"/"show" o id do Spotify, as demais id vazio.
type Page = (String, String);

/// Pilha de paginas visitadas; `pos` aponta para a atual.
struct History {
    pages: Vec<Page>,
    pos: usize,
}
impl History {
    /// Abre uma pagina nova (descarta o "avancar"); false se ja e a atual.
    fn push(&mut self, page: Page) -> bool {
        if self.pages[self.pos] == page {
            return false;
        }
        self.pages.truncate(self.pos + 1);
        self.pages.push(page);
        self.pos += 1;
        true
    }
    fn step(&mut self, back: bool) -> Option<Page> {
        let pos = if back { self.pos.checked_sub(1)? } else { self.pos + 1 };
        let page = self.pages.get(pos)?.clone();
        self.pos = pos;
        Some(page)
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
    app.set_status("Connecting to Spotify...".into());
    show_volume(&app, 0.5);
    app.set_tracks(ModelRc::from(TRACKS.with(|m| m.model.clone())));
    app.set_queue(ModelRc::from(QUEUE.with(|m| m.model.clone())));
    app.set_playlists(ModelRc::from(PLAYLISTS.with(|m| m.model.clone())));
    let w = app.as_weak();
    app.on_library_changed(move || {
        if let Some(app) = w.upgrade() { refresh_library(&app); }
    });
    app.set_shortcuts(ModelRc::from(SHORTCUTS.with(|m| m.model.clone())));
    app.set_shelves(ModelRc::from(SHELVES.with(Rc::clone)));
    app.set_popular(ModelRc::from(POPULAR.with(|m| m.model.clone())));
    app.set_discography(ModelRc::from(DISCO.with(|m| m.model.clone())));
    app.set_search_shelves(ModelRc::from(SEARCH_SHELVES.with(Rc::clone)));
    app.set_search_top(ModelRc::from(TOP.with(|m| m.model.clone())));
    app.set_recent_searches(ModelRc::from(RECENT_SEARCHES.with(|m| m.model.clone())));
    app.set_menu_items(ModelRc::from(MENU.with(Rc::clone)));
    app.set_devices(ModelRc::from(DEVICES.with(Rc::clone)));
    app.set_greeting(greeting().into());
    refresh_home();

    let weak = app.as_weak();
    let covers = Covers::start({
        let weak = weak.clone();
        move |url, (buf, [r, g, b])| {
            let _ = weak.upgrade_in_event_loop(move |app| apply_cover(&app, &url, Image::from_rgba8(buf), Color::from_rgb_u8(r, g, b)));
        }
    });

    wire_recents(&app, &covers);

    let (w, c) = (weak.clone(), covers.clone());
    let t = tx.clone();
    app.on_disco_filter_selected(move |i| {
        let Some(app) = w.upgrade() else { return };
        app.set_disco_filter(i);
        request_appears_on(&t, i);
        show_disco(&app, &c);
    });

    // Callbacks da UI so enviam comandos; o trabalho de rede roda em outra thread.
    let t = tx.clone();
    app.on_play_track(move |uri| { let _ = t.send(Cmd::Play(uri.to_string())); });
    let t = tx.clone();
    app.on_play_context(move |uri| { let _ = t.send(Cmd::PlayContext(uri.to_string(), None)); });
    let t = tx.clone();
    app.on_play_playlist(move |id| { let _ = t.send(Cmd::PlayContext(format!("spotify:playlist:{id}"), None)); });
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
    let (w, t) = (app.as_weak(), tx.clone());
    app.on_npv_toggled(move |open| {
        NPV_OPEN.store(open, Ordering::Relaxed);
        let Some(app) = w.upgrade() else { return };
        if open { let _ = t.send(Cmd::Npv(app.get_now_artist_id().to_string())); }
    });
    let math = app.global::<GridMath>();
    math.on_columns(grid::columns);
    math.on_row(grid::row);
    math.on_col(grid::col);
    math.on_library_columns(library::grid_columns);
    math.on_library_pad(library::grid_pad);
    math.on_header_height(header::height);
    math.on_header_cover(header::cover);
    math.on_content_pad(header::content_pad);
    wire_controls(&app, &tx);
    wire_lists(&app, &tx);
    wire_list_view(&app);
    wire_nav(&app, &tx);
    wire_chips(&app, &tx);
    wire_menus(&app, &tx);
    wire_mini(&app);
    let _ = tx.send(Cmd::Load("liked".into(), LOAD_GEN.load(Ordering::Relaxed)));
    CONTEXT.with(|c| *c.borrow_mut() = "liked".into());

    let tick = Timer::default();
    let w = weak.clone();
    tick.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        let Some(app) = w.upgrade() else { return };
        let (base, since) = POS_CLOCK.get();
        let Some(since) = since else { return };
        let pos = base.saturating_add(since.elapsed().as_millis() as i32);
        let dur = app.get_duration_ms();
        app.set_position_ms(if dur > 0 { pos.min(dur) } else { pos });
        sync_mini(&app);
    });

    thread::spawn(move || worker(weak, rx, covers));
    titlebar::darken(app.window());
    let _snapshot = snapshot_hook(&app, &tx);
    let _mini = mini_hook(&app);
    let _keys = keys_hook(&app);
    let _playtest = playtest_ui(&app);
    // Fechar a janela principal encerra o app mesmo com o mini player aberto.
    app.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    app.run()
}

/// Gancho de teste: com GODRIFY_SNAPSHOT=<png> salva um print da janela apos
/// GODRIFY_SNAPSHOT_DELAY_MS (8000) e sai. GODRIFY_SIZE=WxH (1280x800) fixa o tamanho.
fn snapshot_hook(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) -> Option<Timer> {
    let path = std::env::var("GODRIFY_SNAPSHOT").ok()?;
    let size = std::env::var("GODRIFY_SIZE").ok();
    let (w, h) = size.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or((1280.0, 800.0));
    app.window().set_size(slint::LogicalSize::new(w, h));
    open_test_view(app, tx);
    open_test_library(app);
    seed_home();
    open_test_listsort(app);
    if let Ok(i) = std::env::var("GODRIFY_DISCO") {
        app.invoke_disco_filter_selected(i.parse().unwrap_or(0));
    }
    app.set_list_scroll(std::env::var("GODRIFY_LISTSCROLL").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0));
    app.set_artist_scroll(std::env::var("GODRIFY_SCROLL").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0));
    seed_full(app);
    match std::env::var("GODRIFY_RIGHTPANEL").as_deref() {
        Ok("seed") => seed_npv(app),
        Ok(_) => {
            app.set_npv_open(true);
            app.invoke_npv_toggled(true);
        }
        Err(_) => {}
    }
    if let Some(v) = std::env::var("GODRIFY_VOLUME").ok().and_then(|v| v.parse::<u8>().ok()).filter(|_| std::env::var_os("GODRIFY_DRYRUN").is_some()) {
        show_volume(app, v.min(100) as f32 / 100.0);
    }
    let delay = std::env::var("GODRIFY_SNAPSHOT_DELAY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(8000);
    let weak = app.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, Duration::from_millis(delay), move || {
        let Some(app) = weak.upgrade() else { return };
        let saved = app.window().take_snapshot().map_err(|e| e.to_string()).and_then(|b| {
            image::save_buffer(&path, slint::SharedPixelBuffer::as_bytes(&b), b.width(), b.height(), image::ColorType::Rgba8).map_err(|e| e.to_string())
        });
        match saved {
            Ok(()) => eprintln!("snapshot saved: {path}"),
            Err(e) => eprintln!("snapshot failed: {e}"),
        }
        let _ = slint::quit_event_loop();
    });
    Some(timer)
}

/// GODRIFY_PLAYTEST=liked (API real): toca a 1a faixa da Liked pelo caminho normal da UI (`play-from-list`).
fn playtest_ui(app: &App) -> Option<Timer> {
    if std::env::var("GODRIFY_PLAYTEST").ok()? != "liked" { return None; }
    let weak = app.as_weak();
    let mut done = false;
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        let Some(app) = weak.upgrade() else { return };
        let first = TRACKS.with(|m| m.model.iter().next().map(|t| t.uri));
        let Some(uri) = first.filter(|_| !done) else { return };
        done = true;
        eprintln!("PLAYTEST play_from_list {uri}");
        app.invoke_play_from_list(uri);
    });
    Some(timer)
}

/// GODRIFY_PLAYTEST (API real, no login do worker). `liked`: loga o que toca antes de qualquer comando.
/// `restore|<contexto>|<uri>|<ms>|<tocando>`: devolve esse estado (uri vazio = so pausa).
fn playtest_worker(sp: &rspotify::AuthCodePkceSpotify) {
    let Ok(mode) = std::env::var("GODRIFY_PLAYTEST") else { return };
    let dev = spotify::device_id(sp);
    match mode.split('|').collect::<Vec<_>>()[..] {
        ["liked"] => match spotify::now_playing(sp) {
            Some(n) => eprintln!("PLAYTEST before uri={} ctx={} pos_ms={} playing={} device={}", n.row.uri, n.context_uri, n.position_ms, n.playing, dev.is_some()),
            None => eprintln!("PLAYTEST before nothing device={}", dev.is_some()),
        },
        ["restore", ctx, uri, pos, playing] => {
            let by_context = matches!(ctx.split(':').nth(1), Some("album" | "playlist" | "artist"));
            let started = match uri {
                "" => Ok(()),
                _ if by_context => spotify::play_context(sp, dev.as_deref(), ctx, Some(uri)),
                _ => spotify::play_track(sp, dev.as_deref(), uri),
            };
            thread::sleep(Duration::from_millis(1500));
            let sought = pos.parse().map_or(Ok(()), |ms| spotify::seek(sp, dev.as_deref(), ms));
            let paused = if playing == "true" { Ok(()) } else { spotify::toggle(sp, dev.as_deref(), true) };
            eprintln!("PLAYTEST restore play={started:?} seek={sought:?} pause={paused:?}");
        }
        _ => eprintln!("GODRIFY_PLAYTEST ignorado: {mode}"),
    }
}

/// Gancho de teste: GODRIFY_KEYS="ctrl+right,space" injeta teclas na janela (em processo, nao no SO),
/// uma a cada 500 ms, loga `KEY <combo> search_focused=<bool>` e sai. Use com GODRIFY_DRYRUN=1.
fn keys_hook(app: &App) -> Option<Timer> {
    let keys: Vec<String> = std::env::var("GODRIFY_KEYS").ok()?.split(',').map(str::to_owned).collect();
    app.set_playing_uri("spotify:track:keytest".into());
    app.set_duration_ms(200_000);
    app.set_position_ms(60_000);
    let weak = app.as_weak();
    let mut next = 0;
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        let Some(app) = weak.upgrade() else { return };
        let Some(combo) = keys.get(next) else { return drop(slint::quit_event_loop()) };
        next += 1;
        press_combo(app.window(), combo);
        eprintln!("KEY {combo} search_focused={} shortcuts_open={}", app.get_search_focused(), app.get_shortcuts_open());
    });
    Some(timer)
}

fn press_combo(window: &slint::Window, combo: &str) {
    use slint::{platform::{Key, WindowEvent}, SharedString};
    let named = |name: &str| -> SharedString {
        match name {
            "ctrl" => Key::Control.into(),
            "alt" => Key::Alt.into(),
            "shift" => Key::Shift.into(),
            "right" => Key::RightArrow.into(),
            "left" => Key::LeftArrow.into(),
            "up" => Key::UpArrow.into(),
            "down" => Key::DownArrow.into(),
            "esc" => Key::Escape.into(),
            "space" => " ".into(),
            other => other.into(),
        }
    };
    let texts: Vec<SharedString> = combo.split('+').map(named).collect();
    for text in &texts {
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    }
    for text in texts.iter().rev() {
        window.dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
    }
}

/// GODRIFY_RIGHTPANEL=seed (com GODRIFY_DRYRUN=1): preenche a Now playing view com dados falsos, sem rede.
fn seed_npv(app: &App) {
    let long = "A Very Long Track Title That Must Be Truncated Instead Of Overlapping Anything Else";
    let row = |title: &str, artist: &str| spotify::TrackRow { title: title.into(), artist: artist.into(), ..Default::default() };
    app.set_now_title("Seeded Track Title".into());
    app.set_now_artist("An Extremely Long Artist Name, Another Artist, Yet Another Collaborator".into());
    app.set_now_context("My Seeded Playlist".into());
    app.set_npv_artist_name("An Extremely Long Artist Name".into());
    app.set_npv_followers(followers_label(Some(1_234_567)).into());
    QUEUE.with(|m| m.reset(to_items(vec![row("Next One", "Artist A"), row(long, "Artist B, Artist C"), row("Third", "Artist D")], false)));
    app.set_npv_open(true);
}

/// GODRIFY_FULLSCREEN=1 (com GODRIFY_DRYRUN=1): abre o player em tela cheia com dados falsos, sem rede.
fn seed_full(app: &App) {
    if std::env::var_os("GODRIFY_FULLSCREEN").is_none() || std::env::var_os("GODRIFY_DRYRUN").is_none() { return; }
    let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(64, 64);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % 64) as u8, (i / 64) as u8);
        *p = slint::Rgba8Pixel { r: 30 + x, g: 90 + y, b: 200, a: 255 };
    }
    app.set_now_title("Seeded Track Title".into());
    app.set_now_artist("Seeded Artist, Another Artist".into());
    app.set_now_context("My Seeded Playlist".into());
    app.set_now_cover(Image::from_rgba8(px));
    app.set_now_color(Color::from_rgb_u8(40, 90, 150));
    app.set_playing(true);
    app.set_duration_ms(215_000);
    app.set_position_ms(83_000);
    app.set_shuffle(true);
    app.set_repeat_mode(1);
    show_volume(app, 0.6);
    app.set_full_open(true);
}

/// GODRIFY_VIEW=liked | recent | top:tracks | top:artists | album:<id> | show:<id> | playlist:<id> | artist:<id> | search:<texto> | showall:artist:<id>:<popular|albums|singles|compilations|appears_on>: abre a vista pelo mesmo caminho da UI.
fn open_test_view(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let Ok(view) = std::env::var("GODRIFY_VIEW") else { return };
    let page = match view.split_once(':') {
        Some(("showall", spec)) => return open_test_showall(app, spec),
        Some(("top", kind @ ("tracks" | "artists"))) => return app.invoke_navigate("top".into(), kind.into()),
        Some(("search", q)) => {
            app.set_search_query(q.into());
            app.invoke_search(q.into());
            return app.set_view("search".into());
        }
        None if view == "liked" => ("library", "liked"),
        None if view == "recent" => return app.invoke_navigate("recent".into(), "".into()),
        Some(("playlist", id)) => ("library", id),
        Some((kind @ ("album" | "artist" | "show"), id)) => (kind, id),
        _ => return eprintln!("GODRIFY_VIEW ignorado: {view}"),
    };
    show(app, tx, &(page.0.to_owned(), page.1.to_owned()));
}

/// `artist:<id>:<chip>`: abre o artista, escolhe o chip e clica em "Show all" da discografia.
fn open_test_showall(app: &App, spec: &str) {
    let parts: Vec<&str> = spec.split(':').collect();
    let ["artist", id, chip] = parts[..] else { return eprintln!("GODRIFY_VIEW showall ignorado: {spec}") };
    let Some(i) = ["popular", "albums", "singles", "compilations", "appears_on"].iter().position(|c| *c == chip) else { return eprintln!("chip desconhecido: {chip}") };
    app.invoke_navigate("artist".into(), id.into());
    app.invoke_disco_filter_selected(i as i32);
    app.invoke_navigate("grid".into(), "Discography".into());
}

fn current_pct(app: &App) -> u8 {
    (app.get_volume() * 100.0).round() as u8
}

/// Atualiza volume e nivel do icone juntos.
fn show_volume(app: &App, v: f32) {
    app.set_volume(v);
    app.set_volume_level(volume::icon_level((v * 100.0).round() as u8));
}

/// Seek, volume, shuffle, repeat e like: atualiza a UI na hora e manda o comando.
fn wire_controls(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let (w, t) = (app.as_weak(), tx.clone());
    let seek_debounce = Timer::default();
    app.on_seek(move |ms| {
        hold();
        POS_CLOCK.with(|c| c.set((ms, c.get().1.map(|_| Instant::now()))));
        if let Some(app) = w.upgrade() { app.set_position_ms(ms); }
        let t = t.clone();
        seek_debounce.start(TimerMode::SingleShot, Duration::from_millis(150), move || {
            let _ = t.send(Cmd::Seek(ms as i64));
        });
    });

    let debounce = Rc::new(Timer::default());
    let stored = Rc::new(Cell::new(None::<u8>));
    let send_volume = {
        let (w, t, debounce) = (app.as_weak(), tx.clone(), debounce.clone());
        Rc::new(move |pct: u8| {
            hold();
            if let Some(app) = w.upgrade() { show_volume(&app, pct as f32 / 100.0); }
            let t = t.clone();
            debounce.start(TimerMode::SingleShot, Duration::from_millis(150), move || {
                let _ = t.send(Cmd::Volume(pct));
            });
        })
    };
    let send = send_volume.clone();
    app.on_set_volume(move |v| send((v * 100.0).round() as u8));
    let (w, send) = (app.as_weak(), send_volume.clone());
    app.on_toggle_mute(move || {
        let Some(app) = w.upgrade() else { return };
        let (pct, keep) = volume::toggle_mute(current_pct(&app), stored.get());
        stored.set(keep);
        send(pct);
    });
    let (w, send) = (app.as_weak(), send_volume);
    app.on_wheel_volume(move |d| {
        if let Some(app) = w.upgrade() { send(volume::wheel_step(current_pct(&app), d)); }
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
        if uri.is_empty() || uri.starts_with("spotify:episode:") { return; }
        hold();
        let like = !app.get_now_liked();
        app.set_now_liked(like);
        let _ = t.send(Cmd::Like(uri, like));
    });
}

/// Acrescenta faixas carregadas: sem ordem/filtro vai direto ao fim; senao refaz a visao.
fn add_tracks(app: &App, items: Vec<TrackItem>) {
    if VIEW_MODIFIED.get() || app.get_list_filter() != "" || app.get_list_sort_key() != 0 {
        ALL_TRACKS.with(|a| a.borrow_mut().extend(items));
        return refresh_tracks(app);
    }
    ALL_TRACKS.with(|a| a.borrow_mut().extend(items.iter().cloned()));
    TRACKS.with(|m| m.extend(items));
}

/// Refaz TRACKS (o mostrado) a partir de ALL_TRACKS com a ordem e o filtro atuais.
fn refresh_tracks(app: &App) {
    let order = listsort::order_from_slint(app.get_list_sort_key(), app.get_list_sort_desc());
    let query = app.get_list_filter().to_string();
    VIEW_MODIFIED.set(order.is_some() || !query.trim().is_empty());
    let items = ALL_TRACKS.with(|a| {
        let all = a.borrow();
        let entries: Vec<listsort::Entry> = all
            .iter()
            .map(|t| listsort::Entry { title: &t.title, artist: &t.artist, album: &t.album, added: &t.added, duration_ms: t.duration_ms.max(0) as u64 })
            .collect();
        listsort::visible(&entries, order, &query).into_iter().map(|i| all[i].clone()).collect()
    });
    TRACKS.with(|m| m.reset(items));
}

fn wire_list_view(app: &App) {
    let w = app.as_weak();
    app.on_list_sort_clicked(move |k| {
        let Some(app) = w.upgrade() else { return };
        let Some(key) = listsort::Key::from_i32(k) else { return };
        let current = listsort::order_from_slint(app.get_list_sort_key(), app.get_list_sort_desc());
        let (key, desc) = listsort::order_to_slint(listsort::toggle(current, key));
        app.set_list_sort_key(key);
        app.set_list_sort_desc(desc);
        refresh_tracks(&app);
    });
    let w = app.as_weak();
    app.on_list_filter_changed(move || {
        if let Some(app) = w.upgrade() { refresh_tracks(&app); }
    });
}

/// GODRIFY_LISTSORT=title|album|date|duration[:desc], GODRIFY_LISTFILTER=<texto>: mesmo caminho da UI.
fn open_test_listsort(app: &App) {
    if let Ok(spec) = std::env::var("GODRIFY_LISTSORT") {
        let (name, dir) = spec.split_once(':').unwrap_or((spec.as_str(), "asc"));
        let key = ["title", "album", "date", "duration"].iter().position(|k| *k == name).map_or(0, |i| i as i32 + 1);
        app.set_list_sort_key(key);
        app.set_list_sort_desc(key != 0 && dir == "desc");
    }
    if let Ok(q) = std::env::var("GODRIFY_LISTFILTER") {
        app.set_list_filter(q.into());
    }
    refresh_tracks(app);
}

/// Play na lista aberta (com contexto), play-all e play do artista.
fn wire_lists(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let t = tx.clone();
    app.on_play_from_list(move |uri| {
        let ctx = CONTEXT.with(|c| c.borrow().clone());
        let cmd = if is_window_ctx(&ctx) || VIEW_MODIFIED.get() { liked_window(Some(uri.as_str())) } else { Some(Cmd::PlayContext(ctx, Some(uri.to_string()))) };
        if let Some(cmd) = cmd { let _ = t.send(cmd); }
    });

    let t = tx.clone();
    app.on_play_all(move || {
        let ctx = CONTEXT.with(|c| c.borrow().clone());
        let cmd = if is_window_ctx(&ctx) || VIEW_MODIFIED.get() { liked_window(None) } else { Some(Cmd::PlayContext(ctx, None)) };
        if let Some(cmd) = cmd { let _ = t.send(cmd); }
    });

    let t = tx.clone();
    app.on_play_artist(move || {
        let ctx = CONTEXT.with(|c| c.borrow().clone());
        let _ = t.send(Cmd::PlayContext(ctx, None));
    });

    let t = tx.clone();
    app.on_play_popular(move |uri| {
        let uris: Vec<String> = POPULAR.with(|m| m.model.iter().map(|t| t.uri.to_string()).take(MAX_URIS).collect());
        let _ = t.send(Cmd::PlayUris(uris, uri.to_string()));
    });
}

fn entry(label: &str, action: &str) -> MenuEntry {
    MenuEntry { label: label.into(), action: action.into() }
}

/// Entradas do menu de uma faixa; "like"/"unlike" depende de `liked`.
fn track_entries(t: &TrackItem, liked: bool) -> Vec<MenuEntry> {
    let like = if liked { entry("Remove from your Liked Songs", "unlike") } else { entry("Save to your Liked Songs", "like") };
    let mut items = vec![entry("Add to queue", "queue")];
    if !t.artist_id.is_empty() { items.push(entry("Go to artist", "artist")); }
    if !t.album_id.is_empty() { items.push(entry("Go to album", "album")); }
    if !t.uri.starts_with("spotify:episode:") { items.push(like); }
    items.push(entry("Copy song link", "copy"));
    items
}

/// Menus de contexto (faixa e cabecalho), device picker e as acoes deles.
fn wire_menus(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let t = tx.clone();
    app.on_track_menu(move |track| {
        let _ = t.send(Cmd::CheckLiked(track.uri.to_string()));
        MENU.with(|m| m.set_vec(track_entries(&track, track.liked)));
        MENU_TARGET.with(|c| *c.borrow_mut() = Some(track));
    });

    let w = app.as_weak();
    app.on_header_menu(move || {
        let Some(app) = w.upgrade() else { return };
        let first = TRACKS.with(|m| m.model.row_data(0));
        let mut items = vec![entry("Add to queue", "queue-all")];
        let artist = first.as_ref().filter(|t| app.get_list_album() && !t.artist_id.is_empty());
        if artist.is_some() { items.push(entry("Go to artist", "artist")); }
        MENU.with(|m| m.set_vec(items));
        MENU_TARGET.with(|c| *c.borrow_mut() = first);
    });

    let (w, t) = (app.as_weak(), tx.clone());
    app.on_menu_action(move |action| {
        let Some(app) = w.upgrade() else { return };
        let Some(track) = MENU_TARGET.with(|c| c.borrow().clone()) else { return };
        let uri = track.uri.to_string();
        match action.as_str() {
            "queue" => { let _ = t.send(Cmd::Enqueue(vec![uri])); }
            // ponytail: ate MAX_URIS faixas, uma chamada da API por faixa; so o que ja foi carregado.
            "queue-all" => {
                let uris = TRACKS.with(|m| m.model.iter().map(|t| t.uri.to_string()).take(MAX_URIS).collect());
                let _ = t.send(Cmd::Enqueue(uris));
            }
            "artist" => app.invoke_navigate("artist".into(), track.artist_id),
            "album" => app.invoke_navigate("album".into(), track.album_id),
            "like" | "unlike" => set_liked_everywhere(&app, &t, &uri, action == "like"),
            "copy" => copy_link(&app, &uri),
            _ => {}
        }
    });

    let t = tx.clone();
    app.on_open_devices(move || { let _ = t.send(Cmd::Devices); });
    let t = tx.clone();
    app.on_transfer(move |id| { let _ = t.send(Cmd::Transfer(id.to_string())); });
}

/// Curtir/descurtir: atualiza as listas e o coracao do player na hora e manda o comando.
fn set_liked_everywhere(app: &App, tx: &std::sync::mpsc::Sender<Cmd>, uri: &str, like: bool) {
    hold();
    TRACKS.with(|m| {
        for i in (0..m.model.row_count()).filter(|&i| m.model.row_data(i).is_some_and(|t| t.uri == uri)) {
            if let Some(mut row) = m.model.row_data(i) {
                row.liked = like;
                m.model.set_row_data(i, row);
            }
        }
    });
    ALL_TRACKS.with(|a| a.borrow_mut().iter_mut().filter(|t| t.uri == uri).for_each(|t| t.liked = like));
    if app.get_playing_uri() == uri { app.set_now_liked(like); }
    let _ = tx.send(Cmd::Like(uri.to_owned(), like));
}

/// URL publica de uma faixa ou episodio a partir do URI `spotify:track|episode:<id>`.
fn share_url(uri: &str) -> String {
    let kind = if uri.starts_with("spotify:episode:") { "episode" } else { "track" };
    format!("https://open.spotify.com/{kind}/{}", uri.rsplit(':').next().unwrap_or_default())
}

/// Link publico da faixa na area de transferencia.
fn copy_link(app: &App, uri: &str) {
    let result = arboard::Clipboard::new().and_then(|mut c| c.set_text(share_url(uri)));
    if let Err(e) = result { app.set_status(format!("Couldn't copy the link: {e}").into()); }
}

/// Navegacao: abrir pagina, voltar e avancar.
fn wire_nav(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let (w, t) = (app.as_weak(), tx.clone());
    app.on_navigate(move |view, id| {
        let Some(app) = w.upgrade() else { return };
        let page = feed::canonical(&view, &id);
        if HISTORY.with(|h| h.borrow_mut().push(page.clone())) {
            show(&app, &t, &page);
        }
    });
    for back in [true, false] {
        let (w, t) = (app.as_weak(), tx.clone());
        let step = move || {
            let Some(app) = w.upgrade() else { return };
            if let Some(page) = HISTORY.with(|h| h.borrow_mut().step(back)) {
                show(&app, &t, &page);
            }
        };
        if back { app.on_back(step) } else { app.on_forward(step) }
    }
}

fn show(app: &App, tx: &std::sync::mpsc::Sender<Cmd>, (view, id): &Page) {
    match view.as_str() {
        "library" => open_library(app, tx, id),
        "album" => open_album(app, tx, id),
        "show" => open_show(app, tx, id),
        "artist" => open_artist(app, tx, id),
        "grid" => open_grid(app, id),
        "recent" | "top" => open_feed(app, tx, view, id, feed::DEFAULT_RANGE),
        _ => {}
    }
    app.set_view(feed::slint_view(view, id).into());
    let (pos, len) = HISTORY.with(|h| (h.borrow().pos, h.borrow().pages.len()));
    app.set_can_back(pos > 0);
    app.set_can_forward(pos + 1 < len);
}

/// Pagina "Show all": o titulo da prateleira escolhe o modelo (o mesmo da prateleira, entao capas e chips seguem valendo).
fn open_grid(app: &App, title: &str) {
    let source = match title {
        "Your playlists" => &PLAYLIST_CARDS,
        "Artists" => &FOUND_ARTISTS,
        "Albums" => &FOUND_ALBUMS,
        "Playlists" => &FOUND_PLAYLISTS,
        "Discography" => &DISCO,
        _ => return eprintln!("grade desconhecida: {title}"),
    };
    app.set_chips(ModelRc::default());
    app.set_grid_title(title.into());
    app.set_grid_items(ModelRc::from(source.with(|m| m.model.clone())));
}

/// Vistas completas "Recently played" e "Top tracks/artists" (`chip` = faixa de tempo das mais ouvidas).
fn open_feed(app: &App, tx: &std::sync::mpsc::Sender<Cmd>, view: &str, id: &str, chip: i32) {
    let range = feed::range_api(chip);
    let (feed, title) = match (view, id) {
        ("top", "artists") => (Feed::TopArtists(range), "Your top artists"),
        ("top", _) => (Feed::TopTracks(range), "Top tracks"),
        _ => (Feed::Recent, "Recently played"),
    };
    let epoch = if let Feed::TopArtists(_) = feed {
        let epoch = LOAD_GEN.fetch_add(1, Ordering::Relaxed) + 1;
        TOP_ARTISTS.with(|m| m.reset(Vec::new()));
        app.set_grid_title(title.into());
        app.set_grid_items(ModelRc::from(TOP_ARTISTS.with(|m| m.model.clone())));
        epoch
    } else {
        let epoch = begin_list(app, "", title);
        CONTEXT.with(|c| *c.borrow_mut() = "uris".into());
        app.set_selected_id("".into());
        if matches!(feed, Feed::Recent) { app.set_list_date_label("Played".into()); }
        epoch
    };
    if view == "top" {
        let labels: Vec<slint::SharedString> = feed::RANGES.iter().map(|r| r.0.into()).collect();
        app.set_chips(ModelRc::new(VecModel::from(labels)));
        app.set_chip_selected(chip);
    } else {
        app.set_chips(ModelRc::default());
    }
    let _ = tx.send(Cmd::LoadFeed(feed, epoch));
}

/// Chip da faixa de tempo: recarrega a vista "top" aberta sem mexer no historico.
fn wire_chips(app: &App, tx: &std::sync::mpsc::Sender<Cmd>) {
    let (w, t) = (app.as_weak(), tx.clone());
    app.on_chip_clicked(move |i| {
        let Some(app) = w.upgrade() else { return };
        let (view, id) = HISTORY.with(|h| { let h = h.borrow(); h.pages[h.pos].clone() });
        if view == "top" { open_feed(&app, &t, &view, &id, i); }
    });
}

/// Zera a lista de faixas e invalida cargas antigas; devolve a nova geracao.
fn begin_list(app: &App, kind: &str, title: &str) -> u64 {
    let epoch = LOAD_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    ALL_TRACKS.with(|a| a.borrow_mut().clear());
    TRACKS.with(|m| m.reset(Vec::new()));
    VIEW_MODIFIED.set(false);
    app.set_list_sort_key(0);
    app.set_list_sort_desc(false);
    app.set_list_filter("".into());
    app.set_list_filter_open(false);
    app.set_status("Loading...".into());
    app.set_list_kind(kind.into());
    app.set_list_title(title.into());
    app.set_list_meta("".into());
    app.set_list_count(0);
    app.set_list_album(kind == "Album");
    app.set_list_episodes(kind == "Podcast");
    app.set_list_cover(Image::default());
    app.set_list_cover_url("".into());
    app.set_list_color(NEUTRAL);
    app.set_list_date_label("".into());
    app.set_list_footer_date("".into());
    app.set_list_footer_copy("".into());
    app.set_chips(ModelRc::default());
    epoch
}

fn open_library(app: &App, tx: &std::sync::mpsc::Sender<Cmd>, id: &str) {
    let epoch = begin_list(app, "Playlist", "");
    app.set_selected_id(id.into());
    app.set_list_date_label("Date added".into());
    CONTEXT.with(|c| *c.borrow_mut() = if id == "liked" { id.to_owned() } else { format!("spotify:playlist:{id}") });
    if id == "liked" {
        app.set_list_title("Liked Songs".into());
        app.set_list_count(app.get_liked_count());
    } else if let Some(p) = LIBRARY.with(|l| l.borrow().iter().find(|p| p.id == id).cloned()) {
        app.set_list_title(p.name);
        app.set_list_count(p.total);
        app.set_list_color(COLORS.with(|c| c.borrow().get(p.cover_url.as_str()).copied()).unwrap_or(NEUTRAL));
        app.set_list_cover(p.cover);
        app.set_list_cover_url(p.cover_url);
    }
    let _ = tx.send(Cmd::Load(id.to_owned(), epoch));
}

fn open_album(app: &App, tx: &std::sync::mpsc::Sender<Cmd>, id: &str) {
    let epoch = begin_list(app, "Album", "");
    CONTEXT.with(|c| *c.borrow_mut() = format!("spotify:album:{id}"));
    if let Some(album) = seed_album(id) { return apply_album(app, album); }
    let _ = tx.send(Cmd::LoadAlbum(id.to_owned(), epoch));
}

/// Pagina de um podcast: episodios tocam por URI (CONTEXT "uris"), sem contexto na API.
fn open_show(app: &App, tx: &std::sync::mpsc::Sender<Cmd>, id: &str) {
    let epoch = begin_list(app, "Podcast", "");
    app.set_list_date_label("Release date".into());
    CONTEXT.with(|c| *c.borrow_mut() = "uris".into());
    if let Some(show) = seed_show(id) { return apply_show(app, show); }
    if let Some(p) = LIBRARY.with(|l| l.borrow().iter().find(|p| p.id == id).cloned()) {
        app.set_list_title(p.name);
        app.set_list_color(COLORS.with(|c| c.borrow().get(p.cover_url.as_str()).copied()).unwrap_or(NEUTRAL));
        app.set_list_cover(p.cover);
        app.set_list_cover_url(p.cover_url);
    }
    let _ = tx.send(Cmd::LoadShow(id.to_owned(), epoch));
}

fn open_artist(app: &App, tx: &std::sync::mpsc::Sender<Cmd>, id: &str) {
    let epoch = LOAD_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    POPULAR.with(|m| m.reset(Vec::new()));
    DISCO.with(|m| m.reset(Vec::new()));
    DISCO_ALL.with(|d| d.borrow_mut().clear());
    APPEARS_REQUESTED.set(false);
    app.set_disco_filter(0);
    app.set_artist_name("".into());
    app.set_artist_followers("".into());
    app.set_artist_cover(Image::default());
    app.set_artist_cover_url("".into());
    app.set_artist_color(NEUTRAL);
    app.set_artist_status("Loading...".into());
    CONTEXT.with(|c| *c.borrow_mut() = format!("spotify:artist:{id}"));
    if let Some((data, top, albums)) = seed_artist(id) { return apply_seed_artist(app, data, top, albums); }
    let _ = tx.send(Cmd::LoadArtist(id.to_owned(), epoch));
}

/// Listas sem contexto na API (Liked Songs, Recently played, Top tracks): toca uma janela de URIs.
fn is_window_ctx(ctx: &str) -> bool {
    ctx == "liked" || ctx == "uris"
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

/// Vistas completas alimentadas por endpoints "me/..."; o texto e o `time_range` da API.
#[derive(Debug, Clone, Copy)]
enum Feed {
    Recent,
    TopTracks(&'static str),
    TopArtists(&'static str),
}

#[derive(Debug)]
enum Cmd {
    Load(String, u64),
    PlayUris(Vec<String>, String),
    PlayContext(String, Option<String>),
    LoadAlbum(String, u64),
    LoadShow(String, u64),
    LoadArtist(String, u64),
    LoadAppearsOn(String, u64),
    LoadFeed(Feed, u64),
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
    /// Abriu a Now playing view: carrega fila e artista (id do artista da faixa atual).
    Npv(String),
    Enqueue(Vec<String>),
    CheckLiked(String),
    Devices,
    Transfer(String),
}

const POLL_IDLE: Duration = Duration::from_secs(1);
const POLL_AFTER_CMD: Duration = Duration::from_millis(300);
const POLL_AFTER_TRANSFER: Duration = Duration::from_millis(700);

/// Proximo prazo de poll depois de um comando: `delay` apos agora, mas nunca
/// alem de POLL_IDLE desde o ultimo poll (rajada continua nao adia o poll para sempre).
fn next_deadline(now: Instant, last_poll: Instant, delay: Duration) -> Instant {
    (now + delay).min(last_poll + POLL_IDLE)
}

/// Retry so se o comando falhou por falta de dispositivo e usou um id em cache (pode estar velho).
fn should_retry(r: &Result<(), String>, used_cache: bool) -> bool {
    used_cache && matches!(r, Err(e) if e == spotify::NO_DEVICE)
}

/// Roda um comando do player com o dispositivo em cache (busca por HTTP se vazio).
/// Se falhar com NO_DEVICE usando o cache, descarta, busca de novo e tenta uma vez mais.
fn with_device(sp: &rspotify::AuthCodePkceSpotify, cache: &mut Option<String>, run: impl Fn(Option<&str>) -> Result<(), String>) -> Result<(), String> {
    let used_cache = cache.is_some();
    if !used_cache { *cache = spotify::device_id(sp); }
    let r = run(cache.as_deref());
    if !should_retry(&r, used_cache) { return r; }
    *cache = spotify::device_id(sp);
    run(cache.as_deref())
}

/// Quanto esperar por um comando antes do proximo poll (0 se o prazo ja passou).
fn poll_wait(deadline: Instant, now: Instant) -> Duration {
    deadline.saturating_duration_since(now)
}

#[derive(Default)]
struct WorkerState {
    playing: bool,
    last_uri: String,
    liked: bool,
    refresh_devices: bool,
    dev: Option<String>,
    artists: HashMap<String, spotify::ArtistData>,
}

/// Executa um comando da UI e devolve o resultado e o atraso ate o proximo poll.
fn handle_cmd(sp: &Arc<rspotify::AuthCodePkceSpotify>, ui: &slint::Weak<App>, covers: &Covers, st: &mut WorkerState, cmd: Cmd) -> (Result<(), String>, Duration) {
    let mut delay = POLL_AFTER_CMD;
    let r = match cmd {
        Cmd::Transfer(id) => {
            delay = POLL_AFTER_TRANSFER;
            st.refresh_devices = true;
            st.dev = None;
            spotify::transfer(sp, &id)
        }
        Cmd::Like(uri, like) => {
            let r = spotify::set_liked(sp, &uri, like);
            if r.is_ok() && uri == st.last_uri { st.liked = like; }
            r
        }
        Cmd::Shuffle(on) => spotify::set_shuffle(sp, on),
        Cmd::Repeat(m) => spotify::set_repeat(sp, m),
        Cmd::Devices => load_devices(sp, ui),
        Cmd::CheckLiked(uri) => {
            let liked = if uri.starts_with("spotify:episode:") { None } else { spotify::is_liked(sp, &uri) };
            if let Some(liked) = liked {
                let _ = ui.upgrade_in_event_loop(move |_| mark_menu_liked(&uri, liked));
            }
            Ok(())
        }
        Cmd::Search(q) => {
            run_search(sp, ui, covers, q);
            Ok(())
        }
        Cmd::Queue => {
            load_queue(sp, ui, covers);
            Ok(())
        }
        Cmd::Npv(artist_id) => {
            load_queue(sp, ui, covers);
            load_npv_artist(sp, ui, covers, &mut st.artists, &artist_id);
            Ok(())
        }
        Cmd::Load(..) | Cmd::LoadAlbum(..) | Cmd::LoadShow(..) | Cmd::LoadArtist(..) | Cmd::LoadAppearsOn(..) | Cmd::LoadFeed(..) => {
            spawn_load(sp, ui, covers, cmd);
            Ok(())
        }
        cmd => playback_cmd(sp, ui, covers, st, cmd),
    };
    (r, delay)
}

/// Carregamentos de lista em thread propria, para nao travar o poll.
fn spawn_load(sp: &Arc<rspotify::AuthCodePkceSpotify>, ui: &slint::Weak<App>, covers: &Covers, cmd: Cmd) {
    let (sp, ui, covers) = (sp.clone(), ui.clone(), covers.clone());
    thread::spawn(move || match cmd {
        Cmd::Load(id, epoch) => load_tracks(&sp, &ui, &covers, &id, epoch),
        Cmd::LoadAlbum(id, epoch) => load_album(&sp, &ui, &covers, &id, epoch),
        Cmd::LoadShow(id, epoch) => load_show(&sp, &ui, &covers, &id, epoch),
        Cmd::LoadArtist(id, epoch) => load_artist(&sp, &ui, &covers, &id, epoch),
        Cmd::LoadAppearsOn(id, epoch) => load_appears_on(&sp, &ui, &covers, &id, epoch),
        Cmd::LoadFeed(feed, epoch) => load_feed(&sp, &ui, &covers, feed, epoch),
        _ => {}
    });
}

/// Comandos de reproducao: precisam de um dispositivo (cache + nova tentativa em with_device).
fn playback_cmd(sp: &Arc<rspotify::AuthCodePkceSpotify>, ui: &slint::Weak<App>, covers: &Covers, st: &mut WorkerState, cmd: Cmd) -> Result<(), String> {
    let playing = st.playing;
    let dev = &mut st.dev;
    match cmd {
        Cmd::PlayUris(uris, start) => with_device(sp, dev, |d| spotify::play_uris(sp, d, &uris, &start)),
        Cmd::PlayContext(uri, start) => with_device(sp, dev, |d| spotify::play_context(sp, d, &uri, start.as_deref())),
        Cmd::Play(uri) => with_device(sp, dev, |d| spotify::play_track(sp, d, &uri)),
        Cmd::Toggle => with_device(sp, dev, |d| spotify::toggle(sp, d, playing)),
        Cmd::Skip(f) => with_device(sp, dev, |d| spotify::skip(sp, d, f)),
        Cmd::Seek(ms) => with_device(sp, dev, |d| spotify::seek(sp, d, ms)),
        Cmd::Volume(p) => with_device(sp, dev, |d| spotify::set_volume(sp, d, p)),
        Cmd::Enqueue(uris) => {
            let r = with_device(sp, dev, |d| uris.iter().try_for_each(|u| spotify::enqueue(sp, d, u)));
            if NPV_OPEN.load(Ordering::Relaxed) || QUEUE_OPEN.load(Ordering::Relaxed) { load_queue(sp, ui, covers); }
            r
        }
        _ => Ok(()),
    }
}

fn worker(ui: slint::Weak<App>, rx: std::sync::mpsc::Receiver<Cmd>, covers: Covers) {
    // GODRIFY_DRYRUN=1: sem login nem rede; cada comando so e logado.
    if std::env::var_os("GODRIFY_DRYRUN").is_some() {
        return rx.iter().for_each(|cmd| eprintln!("DRYRUN {cmd:?}"));
    }
    let sp = match spotify::login() {
        Ok(sp) => Arc::new(sp),
        Err(e) => return set_status(&ui, format!("Login failed: {e}")),
    };
    {
        let (sp, ui, covers) = (sp.clone(), ui.clone(), covers.clone());
        thread::spawn(move || {
            load_playlists(&sp, &ui, &covers);
            load_saved(&sp, &ui, &covers, "album", spotify::saved_albums_page);
            load_saved(&sp, &ui, &covers, "show", spotify::saved_shows_page);
        });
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

    playtest_worker(&sp);
    let mut st = WorkerState::default();
    let mut last_poll = Instant::now();
    let mut deadline = last_poll + POLL_IDLE;
    loop {
        // Espera um comando ate o prazo do proximo poll; comandos nao bloqueiam o poll.
        match rx.recv_timeout(poll_wait(deadline, Instant::now())) {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(cmd) => {
            let (r, delay) = handle_cmd(&sp, &ui, &covers, &mut st, cmd);
            if let Err(e) = r {
                if e == spotify::NO_DEVICE { st.dev = None; }
                set_status(&ui, e);
            }
            deadline = next_deadline(Instant::now(), last_poll, delay);
            continue;
            }
        }
        last_poll = Instant::now();
        deadline = last_poll + POLL_IDLE;
        if st.refresh_devices {
            st.refresh_devices = false;
            if let Err(e) = load_devices(&sp, &ui) { set_status(&ui, e); }
        }
        if let Some(now) = spotify::now_playing(&sp) {
            st.playing = now.playing;
            if now.device_id.is_some() { st.dev.clone_from(&now.device_id); }
            if now.row.uri != st.last_uri {
                st.last_uri = now.row.uri.clone();
                st.liked = spotify::is_liked(&sp, &st.last_uri).unwrap_or(false);
                let npv = NPV_OPEN.load(Ordering::Relaxed);
                if npv || QUEUE_OPEN.load(Ordering::Relaxed) { load_queue(&sp, &ui, &covers); }
                if npv { load_npv_artist(&sp, &ui, &covers, &mut st.artists, &now.row.artist_id); }
            }
            let covers = covers.clone();
            let _ = ui.upgrade_in_event_loop(move |app| apply_now(&app, now, st.liked, &covers));
        }
    }
}

/// A resposta de "esta curtida?" chega depois do menu abrir: ajusta o item se o menu ainda e dessa faixa.
fn mark_menu_liked(uri: &str, liked: bool) {
    let same = MENU_TARGET.with(|c| c.borrow().as_ref().is_some_and(|t| t.uri == uri));
    if !same { return; }
    MENU.with(|m| {
        for i in 0..m.row_count() {
            if matches!(m.row_data(i), Some(e) if e.action == "like" || e.action == "unlike") {
                m.set_row_data(i, if liked { entry("Remove from your Liked Songs", "unlike") } else { entry("Save to your Liked Songs", "like") });
            }
        }
    });
}

fn load_devices(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>) -> Result<(), String> {
    let rows = spotify::devices(sp)?;
    let _ = ui.upgrade_in_event_loop(move |app| {
        let items = rows.into_iter().map(|d| DeviceItem { id: d.id.into(), name: d.name.into(), kind: d.kind.into(), active: d.active });
        DEVICES.with(|m| m.set_vec(items.collect::<Vec<_>>()));
        app.set_devices_loaded(true);
    });
    Ok(())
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

/// Artista da faixa atual para o card "About the artist"; cache por id, uma busca so por artista.
fn load_npv_artist(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, cache: &mut HashMap<String, spotify::ArtistData>, id: &str) {
    if id.is_empty() { return clear_npv_artist(ui); }
    if !cache.contains_key(id) {
        match spotify::artist(sp, id) {
            Ok(d) => { cache.insert(id.to_owned(), d); }
            Err(e) => {
                clear_npv_artist(ui);
                return set_status(ui, format!("Couldn't load artist: {e}"));
            }
        }
    }
    let data = cache[id].clone();
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |app| {
        app.set_npv_artist_name(data.name.into());
        app.set_npv_followers(followers_label(data.followers).into());
        app.set_npv_artist_cover_url(data.cover_url.as_str().into());
        covers.request(&data.cover_url);
    });
}

/// Sem artista novo: limpa o card para nao mostrar o da faixa anterior.
fn clear_npv_artist(ui: &slint::Weak<App>) {
    let _ = ui.upgrade_in_event_loop(|app| {
        app.set_npv_artist_name("".into());
        app.set_npv_followers("".into());
        app.set_npv_artist_cover_url("".into());
        app.set_npv_artist_cover(Image::default());
    });
}

/// "1,234,567 followers"; vazio se a API nao trouxe o total.
fn followers_label(n: Option<u64>) -> String {
    n.map(|n| format!("{} followers", thousands(n))).unwrap_or_default()
}

/// Nome do contexto (playlist/album da biblioteca) a partir do URI; vazio se desconhecido.
fn context_name(uri: &str, library: &[PlaylistItem]) -> String {
    let id = match uri.split(':').collect::<Vec<_>>()[..] {
        ["spotify", "playlist" | "album", id] => id,
        _ => return String::new(),
    };
    library.iter().find(|p| p.id == id).map(|p| p.name.to_string()).unwrap_or_default()
}

fn apply_now(app: &App, now: spotify::Now, liked: bool, covers: &Covers) {
    let dur = now.row.duration_ms as i32;
    app.set_now_title(now.row.title.into());
    app.set_now_artist(now.row.artist.into());
    app.set_playing(now.playing);
    app.set_duration_ms(dur);
    app.set_playing_uri(now.row.uri.into());
    app.set_now_artist_id(now.row.artist_id.into());
    app.set_now_context(LIBRARY.with(|l| context_name(&now.context_uri, &l.borrow())).into());
    if !held() {
        let pos = now.position_ms as i32;
        POS_CLOCK.set((pos, now.playing.then(Instant::now)));
        app.set_position_ms(pos);
        app.set_shuffle(now.shuffle);
        app.set_repeat_mode(now.repeat);
        app.set_now_liked(liked);
        if let Some(v) = now.volume { show_volume(app, v); }
    }
    if app.get_now_cover_url() != now.row.cover_url.as_str() {
        app.set_now_cover_url(now.row.cover_url.as_str().into());
        app.set_now_cover(Image::default());
        app.set_now_color(COLORS.with(|c| c.borrow().get(now.row.cover_url.as_str()).copied()).unwrap_or(NEUTRAL));
        covers.request(&now.row.cover_url);
    }
    sync_mini(app);
}

/// Copia o estado de "tocando agora" do App para o mini player (se aberto). Sem rede.
fn sync_mini(app: &App) {
    MINI.with(|m| {
        let m = m.borrow();
        let Some(mini) = m.as_ref() else { return };
        mini.set_now_title(app.get_now_title());
        mini.set_now_artist(app.get_now_artist());
        mini.set_playing(app.get_playing());
        mini.set_position_ms(app.get_position_ms());
        mini.set_duration_ms(app.get_duration_ms());
        mini.set_liked(app.get_now_liked());
        mini.set_cover(app.get_now_cover());
    });
}

/// Botao da barra: cria o mini player na primeira vez; os botoes dele chamam os mesmos callbacks do App (mesmos Cmd).
fn wire_mini(app: &App) {
    let w = app.as_weak();
    app.on_mini_toggled(move |open| {
        let Some(app) = w.upgrade() else { return };
        if let Err(e) = set_mini_visible(&app, open) {
            eprintln!("mini player: {e}");
            app.set_mini_open(false);
        }
    });
}

fn set_mini_visible(app: &App, open: bool) -> Result<(), slint::PlatformError> {
    if !open {
        return MINI.with(|m| m.borrow().as_ref().map_or(Ok(()), |mini| mini.hide()));
    }
    if MINI.with(|m| m.borrow().is_none()) {
        let mini = MiniPlayer::new()?;
        let a = app.as_weak();
        mini.on_toggle({ let a = a.clone(); move || { if let Some(a) = a.upgrade() { a.invoke_toggle(); } } });
        mini.on_next({ let a = a.clone(); move || { if let Some(a) = a.upgrade() { a.invoke_next(); } } });
        mini.on_previous({ let a = a.clone(); move || { if let Some(a) = a.upgrade() { a.invoke_previous(); } } });
        mini.on_seek({ let a = a.clone(); move |ms| { if let Some(a) = a.upgrade() { a.invoke_seek(ms); } } });
        mini.on_toggle_like({ let a = a.clone(); move || { if let Some(a) = a.upgrade() { a.invoke_toggle_like(); } } });
        mini.window().on_close_requested(move || {
            if let Some(a) = a.upgrade() { a.set_mini_open(false); }
            slint::CloseRequestResponse::HideWindow
        });
        MINI.with(|m| *m.borrow_mut() = Some(mini));
    }
    sync_mini(app);
    MINI.with(|m| m.borrow().as_ref().map_or(Ok(()), |mini| mini.show()))
}

/// GODRIFY_MINI=<png> (com GODRIFY_DRYRUN=1): abre o mini player com dados falsos, salva o print dele e sai.
/// Rode so com stealth-run -Desktop: a janela e sempre-no-topo.
fn mini_hook(app: &App) -> Option<Timer> {
    let path = std::env::var("GODRIFY_MINI").ok()?;
    let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(300, 300);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % 300) as u8, (i / 300) as u8);
        *p = slint::Rgba8Pixel { r: x / 2 + 40, g: y / 3 + 60, b: 160, a: 255 };
    }
    app.set_now_title("Seeded Track With A Rather Long Title That Must Elide".into());
    app.set_now_artist("An Extremely Long Artist Name, Another Artist".into());
    app.set_now_cover(Image::from_rgba8(px));
    app.set_duration_ms(240_000);
    app.set_position_ms(90_000);
    app.set_now_liked(true);
    app.set_mini_open(true);
    app.invoke_mini_toggled(true);
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, Duration::from_millis(1500), move || {
        let snap = MINI.with(|m| m.borrow().as_ref().map(|mini| mini.window().take_snapshot()));
        match snap {
            Some(Ok(b)) => match image::save_buffer(&path, slint::SharedPixelBuffer::as_bytes(&b), b.width(), b.height(), image::ColorType::Rgba8) {
                Ok(()) => eprintln!("mini snapshot saved: {path}"),
                Err(e) => eprintln!("mini snapshot failed: {e}"),
            },
            Some(Err(e)) => eprintln!("mini snapshot failed: {e}"),
            None => eprintln!("mini snapshot failed: no mini window"),
        }
        let _ = slint::quit_event_loop();
    });
    Some(timer)
}

fn apply_cover(app: &App, url: &str, img: Image, color: Color) {
    COLORS.with(|c| c.borrow_mut().insert(url.to_owned(), color));
    if app.get_now_cover_url() == url {
        app.set_now_cover(img.clone());
        app.set_now_color(color);
        sync_mini(app);
    }
    if app.get_list_cover_url() == url {
        app.set_list_cover(img.clone());
        app.set_list_color(color);
    }
    if app.get_npv_artist_cover_url() == url {
        app.set_npv_artist_cover(img.clone());
    }
    if app.get_artist_cover_url() == url {
        app.set_artist_cover(img.clone());
        app.set_artist_color(color);
    }
    TOP.with(|m| m.apply(url, &img));
    let found = app.get_search_results();
    for i in 0..found.row_count() {
        if let Some(mut t) = found.row_data(i).filter(|t| t.cover_url == url) {
            t.cover = img.clone();
            found.set_row_data(i, t);
        }
    }
    RECENT_SEARCHES.with(|m| m.apply(url, &img));
    POPULAR.with(|m| m.apply(url, &img));
    DISCO.with(|m| m.apply(url, &img));
    FOUND_ARTISTS.with(|m| m.apply(url, &img));
    FOUND_ALBUMS.with(|m| m.apply(url, &img));
    FOUND_PLAYLISTS.with(|m| m.apply(url, &img));
    TRACKS.with(|m| m.apply(url, &img));
    ALL_TRACKS.with(|a| a.borrow_mut().iter_mut().filter(|t| t.cover_url == url).for_each(|t| t.cover = img.clone()));
    QUEUE.with(|m| m.apply(url, &img));
    PLAYLISTS.with(|m| m.apply(url, &img));
    LIBRARY.with(|l| l.borrow_mut().iter_mut().filter(|p| p.cover_url == url).for_each(|p| p.cover = img.clone()));
    SHORTCUTS.with(|m| m.apply(url, &img));
    RECENT.with(|m| m.apply(url, &img));
    PLAYLIST_CARDS.with(|m| m.apply(url, &img));
    ARTISTS.with(|m| m.apply(url, &img));
    TOP_TRACKS.with(|m| m.apply(url, &img));
    TOP_ARTISTS.with(|m| m.apply(url, &img));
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
            add_tracks(&app, to_items(rows, liked));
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

/// Recentes, mais ouvidas e artistas mais ouvidos: busca no worker e descarta se a vista ja mudou (LOAD_GEN).
fn load_feed(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, feed: Feed, epoch: u64) {
    let now_s = (now_ms() / 1000) as i64;
    let covers = covers.clone();
    let fail = |what: &str, e: String| set_status(ui, format!("Couldn't load {what}: {e}"));
    match feed {
        Feed::TopArtists(range) => match spotify::top_artists(sp, range, 50) {
            Err(e) => fail("top artists", e),
            Ok(artists) => {
                let _ = ui.upgrade_in_event_loop(move |_| {
                    if LOAD_GEN.load(Ordering::Relaxed) != epoch { return; }
                    TOP_ARTISTS.with(|m| m.reset(artists.iter().map(artist_card).collect()));
                    artists.iter().for_each(|a| covers.request(&a.cover_url));
                });
            }
        },
        Feed::Recent | Feed::TopTracks(_) => {
            let rows = match feed {
                Feed::TopTracks(range) => spotify::top_tracks(sp, range, 50),
                _ => spotify::recent_history(sp, now_s),
            };
            match rows {
                Err(e) => fail("songs", e),
                Ok(rows) => {
                    let _ = ui.upgrade_in_event_loop(move |app| {
                        if LOAD_GEN.load(Ordering::Relaxed) != epoch { return; }
                        app.set_status("".into());
                        app.set_list_count(rows.len() as i32);
                        rows.iter().for_each(|r| covers.request(&r.cover_url));
                        add_tracks(&app, to_items(rows, false));
                    });
                }
            }
        }
    }
}

fn load_album(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, id: &str, epoch: u64) {
    let album = match spotify::album(sp, id, || LOAD_GEN.load(Ordering::Relaxed) != epoch) {
        Ok(a) => a,
        Err(e) => return set_status_if_current(ui, epoch, format!("Couldn't load album: {e}")),
    };
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |app| {
        if LOAD_GEN.load(Ordering::Relaxed) != epoch {
            return;
        }
        covers.request(&album.cover_url);
        apply_album(&app, album);
    });
}

/// Mostra o album na lista aberta: faixas, titulo, meta, rodape e URL da capa.
fn apply_album(app: &App, album: spotify::AlbumData) {
    let songs = album.total.max(album.rows.len());
    let total_ms: u64 = album.rows.iter().map(|r| r.duration_ms).sum();
    add_tracks(app, to_items(album.rows, false));
    app.set_status("".into());
    app.set_list_count(songs as i32);
    app.set_list_title(album.name.into());
    app.set_list_meta(format!("{} \u{2022} {} \u{2022} {}", album.artist, album.year, spotify::songs_duration(songs, total_ms)).into());
    app.set_list_footer_date(album.date_long.into());
    app.set_list_footer_copy(album.copyrights.join("\n").into());
    app.set_list_cover_url(album.cover_url.into());
}

fn load_show(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, id: &str, epoch: u64) {
    let show = match spotify::show(sp, id, || LOAD_GEN.load(Ordering::Relaxed) != epoch) {
        Ok(s) => s,
        Err(e) => return set_status_if_current(ui, epoch, format!("Couldn't load podcast: {e}")),
    };
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |app| {
        if LOAD_GEN.load(Ordering::Relaxed) != epoch {
            return;
        }
        covers.request(&show.cover_url);
        apply_show(&app, show);
    });
}

/// Mostra o show na lista aberta: cabecalho, episodios (duracao em "52 min") e a descricao no rodape se for curta.
fn apply_show(app: &App, show: spotify::ShowData) {
    let count = show.total.max(show.rows.len());
    let mut items = to_items(show.rows, false);
    items.iter_mut().for_each(|t| t.duration = podcast::duration_label(t.duration_ms.max(0) as u64).into());
    add_tracks(app, items);
    app.set_status("".into());
    app.set_list_count(count as i32);
    app.set_list_title(show.name.into());
    app.set_list_meta(show.publisher.into());
    if let Some(about) = podcast::about(&show.description) {
        app.set_list_footer_date("About".into());
        app.set_list_footer_copy(about.into());
    }
    app.set_list_cover_url(show.cover_url.into());
}

/// GODRIFY_VIEW=show:seed (com GODRIFY_DRYRUN=1): podcast falso, sem rede. Fora do DRYRUN devolve None.
fn seed_show(id: &str) -> Option<spotify::ShowData> {
    if id != "seed" || std::env::var_os("GODRIFY_DRYRUN").is_none() { return None; }
    let ep = |n: u64, name: &str, desc: &str, date: &str, mins: u64| {
        let item = serde_json::json!({"name": name, "uri": format!("spotify:episode:seed{n}"), "description": desc, "release_date": date, "duration_ms": mins * 60_000 + 15_000});
        podcast::episode_row(&item, "Tech Weekly")
    };
    let rows: Vec<spotify::TrackRow> = [
        ep(1, "The state of Rust GUIs", "We compare Slint, egui and Iced, then argue about which one a desktop music player should use.", "2026-11-28", 52),
        ep(2, "Why every API rate limits you", "A walk through 429 responses, retry budgets and polite clients.\n\nPlus: caching.", "2026-11-21", 38),
        ep(3, "A very long episode title that keeps going to check how the row elides it at the end", "Short note.", "2026-11-14", 95),
        ep(4, "Quick news", "", "2026-11-07", 0),
        ep(5, "Listener mailbag", "Your questions about build times, linkers and why the incremental cache never seems to help when you need it most. We answer all of them in this one.", "2026-10", 61),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(spotify::ShowData {
        name: "Tech Weekly".into(),
        publisher: "Acme Media".into(),
        description: "A short weekly show about software, tools and the people who build them.".into(),
        cover_url: String::new(),
        total: rows.len(),
        rows,
    })
}

/// GODRIFY_VIEW=album:seed (com GODRIFY_DRYRUN=1): album falso de 12 faixas, sem rede. Fora do DRYRUN devolve None.
fn seed_album(id: &str) -> Option<spotify::AlbumData> {
    if id != "seed" || std::env::var_os("GODRIFY_DRYRUN").is_none() { return None; }
    let titles = ["Opening Credits", "Night Drive", "Glass Houses", "A Very Long Track Title That Should Elide Before It Reaches The Duration", "Static", "Slow Burn", "Interlude", "Paper Planes", "Low Tide", "Afterglow", "Hold the Line", "Closing Credits"];
    let rows: Vec<spotify::TrackRow> = titles
        .iter()
        .enumerate()
        .map(|(n, t)| spotify::TrackRow { title: (*t).into(), artist: "The Seeds".into(), uri: format!("spotify:track:seed{n}"), album: "Seed Album".into(), duration_ms: 150_000 + n as u64 * 17_000, ..Default::default() })
        .collect();
    Some(spotify::AlbumData {
        total: rows.len(),
        name: "Seed Album".into(),
        artist: "The Seeds".into(),
        year: "2026".into(),
        date_long: "March 4, 2026".into(),
        copyrights: vec!["\u{a9} 2026 Seed Records".into()],
        cover_url: String::new(),
        rows,
    })
}

/// GODRIFY_VIEW=artist:seed (com GODRIFY_DRYRUN=1): artista falso, sem rede. Fora do DRYRUN devolve None.
fn seed_artist(id: &str) -> Option<(spotify::ArtistData, Vec<spotify::TrackRow>, Vec<spotify::AlbumRow>)> {
    if id != "seed" || std::env::var_os("GODRIFY_DRYRUN").is_none() { return None; }
    let titles = ["Night Drive", "Glass Houses", "A Very Long Popular Track Title That Should Elide Before The Duration", "Static", "Slow Burn"];
    let top = titles
        .iter()
        .enumerate()
        .map(|(n, t)| spotify::TrackRow { title: (*t).into(), artist: "The Seeds".into(), uri: format!("spotify:track:seed{n}"), album: "Seed Album".into(), duration_ms: 150_000 + n as u64 * 17_000, ..Default::default() })
        .collect();
    let album = |n: u32, group: &str, year: &str| spotify::AlbumRow { id: format!("seed{n}"), name: format!("Seed Release {n}"), year: year.into(), date: year.into(), group: group.into(), album_type: group.into(), tracks: 10, cover_url: String::new() };
    let albums = vec![album(1, "album", "2026"), album(2, "single", "2025"), album(3, "album", "2023"), album(4, "compilation", "2021"), album(5, "single", "2019")];
    Some((spotify::ArtistData { name: "The Seeds".into(), followers: Some(1_234_567), cover_url: String::new() }, top, albums))
}

fn apply_seed_artist(app: &App, data: spotify::ArtistData, top: Vec<spotify::TrackRow>, albums: Vec<spotify::AlbumRow>) {
    app.set_artist_status("".into());
    app.set_artist_name(data.name.into());
    app.set_artist_followers(data.followers.map(|n| format!("{} followers", thousands(n))).unwrap_or_default().into());
    POPULAR.with(|m| m.reset(to_items(top, false)));
    DISCO_ALL.with(|d| *d.borrow_mut() = albums);
    let filter = spotify::DiscoFilter::from_index(app.get_disco_filter());
    let cards = DISCO_ALL.with(|d| spotify::disco_select(&d.borrow(), filter)).into_iter().map(album_card).collect();
    DISCO.with(|m| m.reset(cards));
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn album_card(a: spotify::AlbumRow) -> CardItem {
    let kind = a.label();
    CardItem {
        id: a.id.into(),
        kind: "album".into(),
        title: a.name.into(),
        subtitle: format!("{} \u{2022} {kind}", a.year).into(),
        cover_url: a.cover_url.into(),
        ..Default::default()
    }
}

fn load_artist(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, id: &str, epoch: u64) {
    let data = match spotify::artist(sp, id) {
        Ok(d) => d,
        Err(e) => {
            let msg = format!("Couldn't load artist: {e}");
            let _ = ui.upgrade_in_event_loop(move |app| app.set_artist_status(msg.into()));
            return;
        }
    };
    let top = spotify::artist_top_tracks(sp, id, &data.name);
    let albums = spotify::artist_albums(sp, id);
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |app| {
        if LOAD_GEN.load(Ordering::Relaxed) != epoch {
            return;
        }
        app.set_artist_status("".into());
        app.set_artist_name(data.name.into());
        app.set_artist_followers(data.followers.map(|n| format!("{} followers", thousands(n))).unwrap_or_default().into());
        app.set_artist_cover_url(data.cover_url.as_str().into());
        let urls: Vec<String> = top.iter().map(|r| r.cover_url.clone()).collect();
        POPULAR.with(|m| m.reset(to_items(top, false)));
        // "Appears on" pode ter chegado antes (chip escolhido durante a carga): fica.
        DISCO_ALL.with(|d| {
            let mut all = d.borrow_mut();
            all.retain(|r| r.group == "appears_on");
            all.extend(albums);
        });
        show_disco(&app, &covers);
        covers.request(&data.cover_url);
        urls.iter().for_each(|u| covers.request(u));
    });
}

/// Chip "Appears on" (indice 4): busca uma vez por pagina de artista; o id vem do CONTEXT.
fn request_appears_on(tx: &std::sync::mpsc::Sender<Cmd>, chip: i32) {
    if chip != 4 || APPEARS_REQUESTED.replace(true) {
        return;
    }
    let ctx = CONTEXT.with(|c| c.borrow().clone());
    let Some(id) = ctx.strip_prefix("spotify:artist:") else { return APPEARS_REQUESTED.set(false) };
    let _ = tx.send(Cmd::LoadAppearsOn(id.to_owned(), LOAD_GEN.load(Ordering::Relaxed)));
}

fn load_appears_on(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, id: &str, epoch: u64) {
    let rows = spotify::artist_appears_on(sp, id);
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |app| {
        if LOAD_GEN.load(Ordering::Relaxed) != epoch {
            return;
        }
        // Vazio = falha ou nada a mostrar: libera um novo pedido na proxima escolha do chip.
        APPEARS_REQUESTED.set(!rows.is_empty());
        DISCO_ALL.with(|d| d.borrow_mut().extend(rows));
        show_disco(&app, &covers);
    });
}

/// Refaz a fileira da discografia para o chip atual (`disco-filter`) e pede as capas (o cache de capas responde rapido).
fn show_disco(app: &App, covers: &Covers) {
    let filter = spotify::DiscoFilter::from_index(app.get_disco_filter());
    let cards: Vec<CardItem> = DISCO_ALL.with(|d| spotify::disco_select(&d.borrow(), filter)).into_iter().map(album_card).collect();
    cards.iter().for_each(|c| covers.request(&c.cover_url));
    DISCO.with(|m| m.reset(cards));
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
        let _ = ui.upgrade_in_event_loop(move |app| {
            let items: Vec<PlaylistItem> = rows.into_iter().map(|r| playlist_item(r, "playlist")).collect();
            PLAYLIST_CARDS.with(|m| m.extend(items.iter().map(playlist_card).collect()));
            LIBRARY.with(|l| l.borrow_mut().extend(items));
            refresh_library(&app);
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
            album_id: r.album_id.into(),
            artist_id: r.artist_id.into(),
            duration: mmss(r.duration_ms).into(),
            liked,
            cover_url: r.cover_url.into(),
            date: if r.date.is_empty() { listsort::added_label(&r.added) } else { r.date }.into(),
            duration_ms: r.duration_ms.min(i32::MAX as u64) as i32,
            added: r.added.into(),
            ..Default::default()
        })
        .collect()
}

fn run_search(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, query: String) {
    let q = query.trim().to_owned();
    if q.is_empty() {
        let covers = covers.clone();
        let _ = ui.upgrade_in_event_loop(move |app| show_search(&app, spotify::SearchData::default(), String::new(), &covers));
        return;
    }
    let result = spotify::search_all(sp, &q);
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |app| {
        // Ignora resposta velha se o usuario ja digitou outra coisa.
        if app.get_search_query().trim() != q {
            return;
        }
        let (data, msg) = match result {
            Ok(d) if d.tracks.is_empty() && d.artists.is_empty() && d.albums.is_empty() && d.playlists.is_empty() => {
                (d, format!("No results found for \"{q}\""))
            }
            Ok(d) => (d, String::new()),
            Err(e) => (spotify::SearchData::default(), format!("Search failed: {e}")),
        };
        let cards = data.artists.iter().map(|a| &a.cover_url).chain(data.albums.iter().map(|a| &a.cover_url)).chain(data.playlists.iter().map(|p| &p.cover_url)).chain(data.tracks.iter().map(|t| &t.cover_url));
        cards.for_each(|u| covers.request(u));
        show_search(&app, data, msg, &covers);
    });
}

fn show_search(app: &App, data: spotify::SearchData, msg: String, covers: &Covers) {
    show_top(&data, &app.get_search_query(), covers);
    let artists = data.artists.into_iter().map(|a| CardItem { id: a.id.into(), kind: "artist".into(), title: a.name.into(), subtitle: "Artist".into(), cover_url: a.cover_url.into(), ..Default::default() });
    let playlists = data.playlists.into_iter().map(|p| CardItem { id: p.id.into(), kind: "playlist".into(), title: p.name.into(), subtitle: format!("By {}", p.owner).into(), cover_url: p.cover_url.into(), ..Default::default() });
    FOUND_ARTISTS.with(|m| m.reset(artists.collect()));
    FOUND_ALBUMS.with(|m| m.reset(data.albums.into_iter().map(album_card).collect()));
    FOUND_PLAYLISTS.with(|m| m.reset(playlists.collect()));
    let shelves = [shelf_of("Artists", &FOUND_ARTISTS), shelf_of("Albums", &FOUND_ALBUMS), shelf_of("Playlists", &FOUND_PLAYLISTS)];
    SEARCH_SHELVES.with(|m| m.set_vec(shelves.into_iter().flatten().collect::<Vec<_>>()));
    app.set_search_results(ModelRc::from(Rc::new(VecModel::from(to_items(data.tracks, false)))));
    app.set_search_status(msg.into());
}

/// Escolhe e mostra o card "Top result" (so a busca com resultados tem um).
fn show_top(data: &spotify::SearchData, query: &str, covers: &Covers) {
    let artists: Vec<&str> = data.artists.iter().map(|a| a.name.as_str()).collect();
    let albums: Vec<&str> = data.albums.iter().map(|a| a.name.as_str()).collect();
    let tracks: Vec<&str> = data.tracks.iter().map(|t| t.title.as_str()).collect();
    let card = match search::top_result(query, &artists, &albums, &tracks) {
        Some((search::Kind::Artist, i)) => artist_card(&data.artists[i]),
        Some((search::Kind::Album, i)) => {
            let a = &data.albums[i];
            CardItem { id: a.id.as_str().into(), kind: "album".into(), title: a.name.as_str().into(), cover_url: a.cover_url.as_str().into(), ..Default::default() }
        }
        Some((search::Kind::Track, i)) => track_card(&data.tracks[i]),
        None => return TOP.with(|m| m.reset(Vec::new())),
    };
    covers.request(card.cover_url.as_str());
    TOP.with(|m| m.reset(vec![card]));
}

fn recent_card(r: &search::Recent) -> CardItem {
    CardItem { id: r.id.as_str().into(), kind: r.kind.as_str().into(), title: r.name.as_str().into(), subtitle: r.subtitle.as_str().into(), cover_url: r.image.as_str().into(), ..Default::default() }
}

fn refresh_recents(covers: &Covers) {
    let cards: Vec<CardItem> = RECENT_LIST.with(|l| l.borrow().iter().map(recent_card).collect());
    cards.iter().for_each(|c| covers.request(c.cover_url.as_str()));
    RECENT_SEARCHES.with(|m| m.reset(cards));
}

/// Grava a lista (a menos que seja a semente de teste, so em memoria).
fn persist_recents() {
    if !seeded_recents() {
        RECENT_LIST.with(|l| search::save(&l.borrow()));
    }
}

fn seeded_recents() -> bool {
    std::env::var_os("GODRIFY_DRYRUN").is_some() && std::env::var("GODRIFY_RECENTS").is_ok_and(|v| v == "seed")
}

/// Acha o item aberto na busca (top, prateleiras, recentes ou faixas) para guardar como recente.
fn find_opened(app: &App, id: &str, kind: &str) -> Option<search::Recent> {
    let card = [&TOP, &FOUND_ARTISTS, &FOUND_ALBUMS, &FOUND_PLAYLISTS, &RECENT_SEARCHES]
        .iter()
        .find_map(|ix| ix.with(|m| m.model.iter().find(|c| c.id == id && c.kind == kind)))
        .or_else(|| app.get_search_results().iter().find(|t| t.uri == id).map(|t| CardItem { id: t.uri, kind: "track".into(), title: t.title, subtitle: t.artist, cover_url: t.cover_url, ..Default::default() }))?;
    let subtitle = if card.kind == "track" {
        format!("Song \u{2022} {}", card.subtitle)
    } else if card.subtitle.is_empty() {
        search::kind_label(kind).to_owned()
    } else {
        card.subtitle.to_string()
    };
    Some(search::Recent { id: card.id.to_string(), uri: search::uri_of(id, kind), kind: kind.to_owned(), name: card.title.to_string(), subtitle, image: card.cover_url.to_string() })
}

fn wire_recents(app: &App, covers: &Covers) {
    let list = if seeded_recents() { search::seed() } else { search::load() };
    RECENT_LIST.with(|l| *l.borrow_mut() = list);
    refresh_recents(covers);
    let (w, c) = (app.as_weak(), covers.clone());
    app.on_search_opened(move |id, kind| {
        let Some(app) = w.upgrade() else { return };
        let Some(item) = find_opened(&app, &id, &kind) else { return };
        RECENT_LIST.with(|l| search::push_front(&mut l.borrow_mut(), item));
        persist_recents();
        refresh_recents(&c);
    });
    let c = covers.clone();
    app.on_remove_recent(move |id, kind| {
        RECENT_LIST.with(|l| search::remove(&mut l.borrow_mut(), &search::uri_of(&id, &kind)));
        persist_recents();
        refresh_recents(&c);
    });
    let c = covers.clone();
    app.on_clear_recents(move || {
        RECENT_LIST.with(|l| l.borrow_mut().clear());
        persist_recents();
        refresh_recents(&c);
    });
}

/// Como `set_status`, mas descarta a mensagem se o usuario ja foi para outra vista (LOAD_GEN).
fn set_status_if_current(ui: &slint::Weak<App>, epoch: u64, msg: String) {
    eprintln!("status: {msg}");
    let _ = ui.upgrade_in_event_loop(move |app| {
        if LOAD_GEN.load(Ordering::Relaxed) == epoch { app.set_status(msg.into()); }
    });
}

fn set_status(ui: &slint::Weak<App>, msg: String) {
    eprintln!("status: {msg}");
    let _ = ui.upgrade_in_event_loop(move |app| app.set_status(msg.into()));
}

/// Rotulo do tipo de item da Library ("playlist", "album" ou "show").
fn kind_label(kind: &str) -> &'static str {
    match kind {
        "album" => "Album",
        "show" => "Podcast",
        _ => "Playlist",
    }
}

fn playlist_item(p: spotify::PlaylistRow, kind: &str) -> PlaylistItem {
    let label = kind_label(kind);
    PlaylistItem {
        id: p.id.into(),
        name: p.name.into(),
        subtitle: format!("{label} \u{2022} {}", p.owner).into(),
        kind: kind.into(),
        creator: p.owner.into(),
        cover_url: p.cover_url.into(),
        total: p.total as i32,
        ..Default::default()
    }
}

type SavedPage = fn(&rspotify::AuthCodePkceSpotify, u32) -> Result<(Vec<spotify::PlaylistRow>, u32), String>;

/// Albuns e shows salvos entram na Library depois das playlists (scope user-library-read, que ja temos).
fn load_saved(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers, kind: &'static str, fetch: SavedPage) {
    let mut offset = 0;
    loop {
        let (rows, total) = match fetch(sp, offset) {
            Ok(p) => p,
            Err(e) => return set_status(ui, format!("Couldn't load saved {kind}s: {e}")),
        };
        for r in &rows {
            covers.request(&r.cover_url);
        }
        let _ = ui.upgrade_in_event_loop(move |app| {
            LIBRARY.with(|l| l.borrow_mut().extend(rows.into_iter().map(|r| playlist_item(r, kind))));
            refresh_library(&app);
        });
        offset += 50;
        if offset >= total {
            return;
        }
    }
}

/// Refaz a lista da sidebar a partir de LIBRARY com o filtro, a busca e a ordem atuais da UI.
fn refresh_library(app: &App) {
    let (filter, query, sort) = (library::Filter::from_i32(app.get_lib_filter()), app.get_lib_query(), library::Sort::from_i32(app.get_lib_sort()));
    app.set_show_liked(library::liked_visible(filter, &query));
    let items = LIBRARY.with(|l| {
        let all = l.borrow();
        let entries: Vec<library::Entry> = all.iter().map(|p| library::Entry { kind: &p.kind, name: &p.name, creator: &p.creator }).collect();
        library::visible(&entries, filter, &query, sort).into_iter().map(|i| all[i].clone()).collect()
    });
    PLAYLISTS.with(|m| m.reset(items));
}

/// GODRIFY_LIBFILTER=playlists|albums|podcasts, GODRIFY_LIBQUERY=<texto>, GODRIFY_LIBSORT=alpha|creator, GODRIFY_LIBVIEW=list|compact|grid, GODRIFY_LIBCOLLAPSED=1: mesmo caminho da UI.
fn open_test_library(app: &App) {
    match std::env::var("GODRIFY_LIBFILTER").as_deref() {
        Ok("playlists") => app.set_lib_filter(1),
        Ok("albums") => app.set_lib_filter(2),
        Ok("podcasts") => app.set_lib_filter(3),
        _ => {}
    }
    match std::env::var("GODRIFY_LIBSORT").as_deref() {
        Ok("alpha") => app.set_lib_sort(1),
        Ok("creator") => app.set_lib_sort(2),
        _ => {}
    }
    if let Some(mode) = std::env::var("GODRIFY_LIBVIEW").ok().and_then(|v| library::ViewMode::parse(&v)) {
        app.set_lib_view(mode as i32);
    }
    app.set_lib_collapsed(library::collapsed_from_env(std::env::var("GODRIFY_LIBCOLLAPSED").ok().as_deref()));
    if let Ok(q) = std::env::var("GODRIFY_LIBQUERY") {
        app.set_lib_query(q.into());
    }
    seed_library();
    app.invoke_library_changed();
}

/// GODRIFY_LIBSEED=1 (com GODRIFY_DRYRUN=1): enche a Library com itens falsos, sem rede.
fn seed_library() {
    if std::env::var_os("GODRIFY_LIBSEED").is_none() || std::env::var_os("GODRIFY_DRYRUN").is_none() { return; }
    let item = |name: &str, kind: &str, creator: &str| PlaylistItem {
        id: name.into(),
        name: name.into(),
        subtitle: format!("{} \u{2022} {creator}", kind_label(kind)).into(),
        kind: kind.into(),
        creator: creator.into(),
        ..Default::default()
    };
    let rows = [("Road Trip", "playlist", "me"), ("Abbey Road", "album", "The Beatles"), ("Chill Vibes", "playlist", "Ann"), ("Discovery", "album", "Daft Punk"), ("Gym", "playlist", "me"), ("Nevermind", "album", "Nirvana"), ("Tech Weekly", "show", "Acme Media"), ("The Long Walk", "show", "Jane Doe")];
    LIBRARY.with(|l| l.borrow_mut().extend(rows.iter().map(|(n, k, c)| item(n, k, c))));
}

/// GODRIFY_HOMESEED=1 (com GODRIFY_DRYRUN=1): enche a Home com cards falsos, sem rede.
fn seed_home() {
    if std::env::var_os("GODRIFY_HOMESEED").is_none() || std::env::var_os("GODRIFY_DRYRUN").is_none() { return; }
    let card = |kind: &str, n: usize| CardItem { id: format!("{kind}{n}").into(), kind: kind.into(), title: format!("Seeded {kind} {n}").into(), subtitle: "Some subtitle text".into(), ..Default::default() };
    let cards = |kind: &str| (0..12).map(|n| card(kind, n)).collect::<Vec<_>>();
    PLAYLIST_CARDS.with(|m| m.reset(cards("playlist")));
    RECENT.with(|m| m.reset(cards("album")));
    ARTISTS.with(|m| m.reset(cards("artist")));
    refresh_home();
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

/// Prateleira com os cards do modelo, ou nada se estiver vazio.
fn shelf_of(title: &str, ix: &'static std::thread::LocalKey<Indexed<CardItem>>) -> Option<Shelf> {
    ix.with(|m| (m.model.row_count() > 0).then(|| Shelf { title: title.into(), items: ModelRc::from(m.model.clone()) }))
}

/// Atalhos (Liked Songs + 7 primeiras playlists) e prateleiras que tem conteudo.
fn refresh_home() {
    let liked = CardItem { id: "liked".into(), kind: "liked".into(), title: "Liked Songs".into(), subtitle: "Playlist".into(), ..Default::default() };
    let first = PLAYLIST_CARDS.with(|m| m.model.iter().take(7).collect::<Vec<_>>());
    SHORTCUTS.with(|m| m.reset(std::iter::once(liked).chain(first).collect()));
    let shelves = [shelf_of("Recently played", &RECENT), shelf_of("Your playlists", &PLAYLIST_CARDS), shelf_of("Your top artists", &ARTISTS), shelf_of("Your top tracks", &TOP_TRACKS)];
    SHELVES.with(|m| m.set_vec(shelves.into_iter().flatten().collect::<Vec<_>>()));
}

fn track_card(r: &spotify::TrackRow) -> CardItem {
    CardItem { id: r.uri.as_str().into(), kind: "track".into(), title: r.title.as_str().into(), subtitle: r.artist.as_str().into(), cover_url: r.cover_url.as_str().into(), ..Default::default() }
}

fn artist_card(a: &spotify::ArtistRow) -> CardItem {
    CardItem { id: a.id.as_str().into(), kind: "artist".into(), title: a.name.as_str().into(), subtitle: "Artist".into(), cover_url: a.cover_url.as_str().into(), ..Default::default() }
}

/// Prateleiras que vem da Web API; se um endpoint falhar (403/restrito) a prateleira some.
fn load_home(sp: &rspotify::AuthCodePkceSpotify, ui: &slint::Weak<App>, covers: &Covers) {
    let recent = spotify::recently_played(sp).unwrap_or_default();
    let artists = spotify::top_artists(sp, feed::range_api(feed::DEFAULT_RANGE), 20).unwrap_or_default();
    let top = spotify::top_tracks(sp, feed::range_api(feed::DEFAULT_RANGE), 20).unwrap_or_default();
    let covers = covers.clone();
    let _ = ui.upgrade_in_event_loop(move |_| {
        RECENT.with(|m| m.reset(recent.iter().map(track_card).collect()));
        ARTISTS.with(|m| m.reset(artists.iter().map(artist_card).collect()));
        TOP_TRACKS.with(|m| m.reset(top.iter().map(track_card).collect()));
        refresh_home();
        let urls = recent.iter().map(|r| &r.cover_url).chain(artists.iter().map(|a| &a.cover_url)).chain(top.iter().map(|r| &r.cover_url));
        urls.for_each(|u| covers.request(u));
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_wait_saturates_and_last_command_wins() {
        let t0 = Instant::now();
        assert_eq!(poll_wait(t0 + POLL_AFTER_CMD, t0), POLL_AFTER_CMD);
        assert_eq!(poll_wait(t0, t0 + POLL_IDLE), Duration::ZERO);
        // Dois comandos seguidos: o prazo do segundo vence, um unico poll depois do ultimo.
        let t1 = t0 + Duration::from_millis(100);
        assert_eq!(poll_wait(t1 + POLL_AFTER_CMD, t1), POLL_AFTER_CMD);
    }

    #[test]
    fn followers_label_formats_or_empties() {
        assert_eq!(followers_label(Some(1_234_567)), "1,234,567 followers");
        assert_eq!(followers_label(Some(12)), "12 followers");
        assert_eq!(followers_label(None), "");
    }

    #[test]
    fn context_name_resolves_known_playlist_and_album_only() {
        let item = |id: &str, name: &str| PlaylistItem { id: id.into(), name: name.into(), ..Default::default() };
        let lib = [item("p1", "Mix"), item("b1", "Album One")];
        assert_eq!(context_name("spotify:playlist:p1", &lib), "Mix");
        assert_eq!(context_name("spotify:album:b1", &lib), "Album One");
        assert_eq!(context_name("spotify:playlist:zz", &lib), "");
        assert_eq!(context_name("spotify:artist:p1", &lib), "");
        assert_eq!(context_name("", &lib), "");
    }

    #[test]
    fn next_deadline_caps_deferral() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        // Ocioso (sem comando): o prazo e POLL_IDLE depois do ultimo poll.
        assert_eq!(poll_wait(t0 + POLL_IDLE, t0), POLL_IDLE);
        // Rajada curta: um poll 300ms depois do ultimo comando.
        assert_eq!(next_deadline(t0 + ms(100), t0, POLL_AFTER_CMD), t0 + ms(400));
        // Rajada longa: nunca mais de POLL_IDLE depois do poll anterior.
        assert_eq!(next_deadline(t0 + ms(900), t0, POLL_AFTER_CMD), t0 + POLL_IDLE);
        assert_eq!(next_deadline(t0 + ms(950), t0, POLL_AFTER_TRANSFER), t0 + POLL_IDLE);
    }

    #[test]
    fn retry_only_on_no_device_with_cached_id() {
        let no_dev: Result<(), String> = Err(spotify::NO_DEVICE.into());
        assert!(should_retry(&no_dev, true));
        assert!(!should_retry(&no_dev, false));
        assert!(!should_retry(&Err("boom".into()), true));
        assert!(!should_retry(&Ok(()), true));
    }

    #[test]
    fn track_menu_maps_to_actions() {
        let t = TrackItem { artist_id: "A1".into(), album_id: "B1".into(), ..Default::default() };
        let acts: Vec<String> = track_entries(&t, false).iter().map(|e| e.action.to_string()).collect();
        assert_eq!(acts, ["queue", "artist", "album", "like", "copy"]);
        let bare = track_entries(&TrackItem::default(), true);
        assert_eq!(bare.iter().map(|e| e.action.to_string()).collect::<Vec<_>>(), ["queue", "unlike", "copy"]);
        assert_eq!(share_url("spotify:track:abc123"), "https://open.spotify.com/track/abc123");
        assert_eq!(share_url("spotify:episode:e9"), "https://open.spotify.com/episode/e9");
    }
}
