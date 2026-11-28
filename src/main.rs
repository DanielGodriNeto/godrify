mod spotify;

use slint::{ModelRc, SharedString, VecModel};
use std::{rc::Rc, sync::Arc, thread, time::Duration};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
    app.set_status("Connecting to Spotify...".into());

    // Callbacks da UI so enviam comandos; o trabalho de rede roda em outra thread.
    let t = tx.clone();
    app.on_play_track(move |uri| { let _ = t.send(Cmd::Play(uri.to_string())); });
    let t = tx.clone();
    app.on_toggle(move || { let _ = t.send(Cmd::Toggle); });
    let t = tx.clone();
    app.on_next(move || { let _ = t.send(Cmd::Skip(true)); });
    let t = tx.clone();
    app.on_previous(move || { let _ = t.send(Cmd::Skip(false)); });

    let weak = app.as_weak();
    thread::spawn(move || worker(weak, rx));
    app.run()
}

enum Cmd {
    Play(String),
    Toggle,
    Skip(bool),
}

fn worker(ui: slint::Weak<App>, rx: std::sync::mpsc::Receiver<Cmd>) {
    let sp = match spotify::login() {
        Ok(sp) => Arc::new(sp),
        Err(e) => return set_status(&ui, format!("Login failed: {e}")),
    };
    match spotify::liked_tracks(&sp) {
        Ok(rows) => {
            let _ = ui.upgrade_in_event_loop(move |app| {
                let items: Vec<TrackItem> = rows
                    .into_iter()
                    .map(|r| TrackItem { title: r.title.into(), artist: r.artist.into(), uri: r.uri.into() })
                    .collect();
                app.set_tracks(ModelRc::from(Rc::new(VecModel::from(items))));
                app.set_status("".into());
            });
        }
        Err(e) => set_status(&ui, format!("Couldn't load songs: {e}")),
    }

    let mut playing = false;
    loop {
        // Espera um comando por 1 s; se nao vier, so atualiza o "tocando agora".
        if let Ok(cmd) = rx.recv_timeout(Duration::from_secs(1)) {
            let r = match cmd {
                Cmd::Play(uri) => spotify::play_track(&sp, &uri),
                Cmd::Toggle => spotify::toggle(&sp, playing),
                Cmd::Skip(f) => spotify::skip(&sp, f),
            };
            if let Err(e) = r {
                set_status(&ui, e);
            }
            thread::sleep(Duration::from_millis(300));
        }
        if let Some(now) = spotify::now_playing(&sp) {
            playing = now.playing;
            let _ = ui.upgrade_in_event_loop(move |app| {
                app.set_now_title(SharedString::from(now.title));
                app.set_now_artist(SharedString::from(now.artist));
                app.set_playing(now.playing);
            });
        }
    }
}

fn set_status(ui: &slint::Weak<App>, msg: String) {
    let _ = ui.upgrade_in_event_loop(move |app| app.set_status(msg.into()));
}
