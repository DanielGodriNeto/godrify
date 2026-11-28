mod covers;
mod spotify;

use covers::Covers;
use slint::{Image, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::Cell,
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

thread_local! {
    /// (posicao em ms no ultimo poll, instante do poll se estiver tocando) para interpolar a barra.
    static POS_CLOCK: Cell<(i32, Option<Instant>)> = const { Cell::new((0, None)) };
}

fn main() -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
    app.set_status("Connecting to Spotify...".into());
    app.set_volume(0.5);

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
    app.on_toggle(move || { let _ = t.send(Cmd::Toggle); });
    let t = tx.clone();
    app.on_next(move || { let _ = t.send(Cmd::Skip(true)); });
    let t = tx.clone();
    app.on_previous(move || { let _ = t.send(Cmd::Skip(false)); });
    let t = tx.clone();
    app.on_search(move |q| { let _ = t.send(Cmd::Search(q.to_string())); });
    wire_controls(&app, &tx);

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

enum Cmd {
    Play(String),
    Toggle,
    Skip(bool),
    Search(String),
    Seek(i64),
    Volume(u8),
    Shuffle(bool),
    Repeat(i32),
    Like(String, bool),
}

fn worker(ui: slint::Weak<App>, rx: std::sync::mpsc::Receiver<Cmd>, covers: Covers) {
    let sp = match spotify::login() {
        Ok(sp) => Arc::new(sp),
        Err(e) => return set_status(&ui, format!("Login failed: {e}")),
    };
    match spotify::liked_page(&sp, 0) {
        Ok((rows, total)) => {
            let _ = ui.upgrade_in_event_loop(move |app| {
                app.set_tracks(ModelRc::from(Rc::new(VecModel::from(to_items(rows)))));
                app.set_status("".into());
                let _ = total;
            });
        }
        Err(e) => set_status(&ui, format!("Couldn't load songs: {e}")),
    }

    let mut playing = false;
    let mut last_uri = String::new();
    let mut liked = false;
    loop {
        // Espera um comando por 1 s; se nao vier, so atualiza o "tocando agora".
        if let Ok(cmd) = rx.recv_timeout(Duration::from_secs(1)) {
            let r = match cmd {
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
            }
            let covers = covers.clone();
            let _ = ui.upgrade_in_event_loop(move |app| apply_now(&app, now, liked, &covers));
        }
    }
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
        app.set_now_cover(img);
    }
}

fn mmss(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}

fn to_items(rows: Vec<spotify::TrackRow>) -> Vec<TrackItem> {
    rows.into_iter()
        .map(|r| TrackItem {
            title: r.title.into(),
            artist: r.artist.into(),
            uri: r.uri.into(),
            album: r.album.into(),
            duration: mmss(r.duration_ms).into(),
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
            Ok(rows) => (to_items(rows), String::new()),
            Err(e) => (Vec::new(), format!("Search failed: {e}")),
        };
        app.set_search_results(ModelRc::from(Rc::new(VecModel::from(items))));
        app.set_search_status(msg.into());
    });
}

fn set_status(ui: &slint::Weak<App>, msg: String) {
    let _ = ui.upgrade_in_event_loop(move |app| app.set_status(msg.into()));
}
