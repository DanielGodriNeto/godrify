English | [Português](README.pt-BR.md)

# Godrify

A desktop client in Rust (Slint) that controls Spotify, with a look inspired by the official app.

## State

Works today:

- Login (OAuth PKCE).
- Liked Songs list (first 50).
- Play a track, play/pause, next and previous.
- "Now playing" bar.

In progress: playlists, search, queue, volume and seek.

The UI is in English. A Portuguese translation is planned.

## How it works

Audio plays in the official Spotify app, which must be open. The account must be Premium. Godrify controls playback through the Web API.

We tried `librespot` to play audio directly in Godrify. Spotify blocks this with `error audio key` on this account.

```mermaid
flowchart LR
    UI["Godrify UI (Slint)"] --> W["Worker thread"]
    W --> API["Spotify Web API"]
    API --> APP["Official Spotify app (plays the audio)"]
```

## How to run

1. Create an app at https://developer.spotify.com/dashboard with the redirect URI `http://127.0.0.1:8888/callback`.
2. Save the Client ID in `~/.config/godrify/spotify_client_id.txt`.
3. Run:

```sh
cargo run
```

The first time, the app opens the login in your browser. The token is saved in `~/.config/godrify/token.json`.

The app is in Spotify's development mode, so it accepts up to 5 users.

## License

GPL-3.0. See [LICENSE](LICENSE). Slint is used under the GPL-3.0 license.

> Note: this is an independent project, not related to Spotify. No Spotify asset or trademark is included.
