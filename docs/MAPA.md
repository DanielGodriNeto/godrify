# Mapa do Godrify

Cliente desktop (Rust + Slint) que **controla** o app oficial do Spotify pela Web API.
O áudio toca no app oficial. O Godrify só manda comandos e mostra o estado.

Índice de símbolos: `codegraph init` já rodou (pasta `.codegraph/`, ignorada pelo git). Use o MCP `codegraph` antes de varrer arquivos.

## Arquitetura

```mermaid
flowchart LR
  subgraph UI["Thread da UI (Slint event loop)"]
    SL["ui/*.slint<br/>App (app.slint)"]
    WIRE["main.rs: wire_* / show / open_*<br/>apply_now / apply_cover"]
    TL["thread_local: TRACKS, PLAYLISTS,<br/>POPULAR, DISCO, MENU, COLORS, HISTORY..."]
    TICK["Timer 250 ms<br/>POS_CLOCK"]
  end
  subgraph W["Thread worker (main.rs:500)"]
    LOOP["loop: recv_timeout 1 s<br/>Cmd -> spotify::* ; senão now_playing"]
    SUB["threads curtas:<br/>load_tracks / load_album / load_artist<br/>load_playlists / load_home"]
  end
  SP["spotify.rs<br/>rspotify PKCE + JSON cru"]
  API[("Spotify Web API")]
  APP["App oficial do Spotify<br/>(toca o áudio)"]
  CV["covers.rs<br/>3 threads: ureq + image + cor dominante"]
  CDN[("CDN de capas")]

  SL -- "callbacks (on_*)" --> WIRE
  WIRE -- "mpsc::Sender&lt;Cmd&gt;" --> LOOP
  LOOP --> SP
  SUB --> SP
  SP <--> API
  API <--> APP
  LOOP -- "upgrade_in_event_loop" --> WIRE
  SUB -- "upgrade_in_event_loop" --> WIRE
  WIRE -- "set_* / VecModel" --> SL
  WIRE <--> TL
  SUB -- "covers.request(url)" --> CV
  CV <--> CDN
  CV -- "callback(url, pixels, cor)" --> WIRE
  TICK --> SL
```

Regras do fluxo:

- A UI nunca faz rede. Os callbacks só enviam um `Cmd` (`main.rs:478`).
- Resultados voltam por `upgrade_in_event_loop` e mexem nos modelos `thread_local` (`main.rs:99`).
- Cargas de lista usam `LOAD_GEN` (`main.rs:39`). Resposta de geração antiga é descartada.
- `hold()` (`main.rs:28`) segura o poll por 2 s depois de uma ação do usuário. A barra não "pula".
- Capas: o worker chama `covers.request(url)`. A capa volta em `apply_cover` (`main.rs:660`) e é distribuída a todos os modelos via `Indexed::apply` (`main.rs:88`, índice url -> linhas).

## Estado e onde ele vive

| Estado | Onde | Quem escreve |
|---|---|---|
| Propriedades da janela (`now-*`, `position-ms`, `view`, `list-*`, `artist-*`) | `ui/app.slint:17-60` | `apply_now`, `begin_list`, `open_*`, `load_*` |
| Modelos de linhas (faixas, playlists, cards) | `thread_local` `main.rs:99-108` (`Indexed<T>`) | UI thread só |
| Contexto da lista aberta (`liked` ou `spotify:...`) | `CONTEXT` `main.rs:113` | `open_library/album/artist`, start |
| Histórico de navegação | `HISTORY` `main.rs:111` (`History` `:127`) | `wire_nav` |
| Menu de contexto | `MENU`, `MENU_TARGET` `main.rs:116-117` | `wire_menus` |
| Cor por capa | `COLORS` `main.rs:110` | `apply_cover` |
| Posição interpolada | `POS_CLOCK` `main.rs:120` + Timer `main.rs:200` | `apply_now`, `on_seek` |
| Fila aberta? | `QUEUE_OPEN` `main.rs:37` | `on_queue_toggled` |
| Token e client id | `~/.config/godrify/` (não abrir) | `spotify.rs` |

## Features

### Login PKCE
- `spotify::login` `spotify.rs:97`: usa token em cache, renova (`refresh_token`), senão pede login novo.
- `wait_for_code` `spotify.rs:144`: escuta em `127.0.0.1:8888`, ignora conexões vazias, devolve o `code`.
- Só imprime a URL (`spotify.rs:138`). Não abre o navegador.
- Chamado no início do worker: `main.rs:501`. Falha vira `Login failed: ...` em `status`.
- Scopes em `spotify.rs:101-111`.

### Biblioteca e Liked Songs
- Início: `Cmd::Load("liked")` `main.rs:197`. `CONTEXT = "liked"` `main.rs:198`.
- `load_tracks` `main.rs:685`: pagina de 50 em 50, anexa em `TRACKS`, pede capas.
- `spotify::liked_page` `spotify.rs:229`. Total: `liked_total` `spotify.rs:434` (thread no `main.rs:513`).
- Liked não tem contexto na API: `liked_window` `main.rs:467` manda até 100 URIs.
- Slint: `Sidebar` `ui/sidebar.slint:72` (chip Liked, `LibraryRow` `:26`), `TrackList` `ui/tracklist.slint:175`, `TrackRow` `:7`.
- Curtir: `set_liked_everywhere` `main.rs:357`, `spotify::set_liked` `:391`, `is_liked` `:398`.

### Playlists
- `load_playlists` `main.rs:794` -> `spotify::playlists_page` `spotify.rs:266`. Alimenta `PLAYLISTS` (sidebar), `PLAYLIST_CARDS` (home) e chama `refresh_home`.
- Abrir: `open_library` `main.rs:428` -> `Cmd::Load(id)` -> `spotify::playlist_page` `spotify.rs:237`.
- Fallback 403 de terceiros: `playlist_fallback` `spotify.rs:250` (usa `catch_unwind`).
- Tocar: `on_play_from_list` / `on_play_all` `main.rs:270-281` -> `Cmd::PlayContext` -> `spotify::play_context` `spotify.rs:324`.
- Slint: `Sidebar`, `TrackList`.

### Páginas de álbum e artista
- Navegação: `wire_nav` `main.rs:379`, `show` `:400`, `History` `:127`. Slint: `callback navigate(view, id)` `ui/app.slint`, `if root.view == ...` troca a view.
- Álbum: `open_album` `main.rs:445` -> `load_album` `:720` -> `spotify::album` `spotify.rs:473`. Reusa `TrackList` com `album-mode`.
- Artista: `open_artist` `main.rs:451` -> `load_artist` `:765` -> `spotify::artist` `:496`, `artist_top_tracks` `:506` (fallback para busca), `artist_albums` `:517`.
- Listas do artista: `POPULAR` (faixas), `DISCO` (cards `album_card` `main.rs:753`).
- Slint: `ArtistView` `ui/artist.slint:6`, cards `ShelfCard` `ui/home.slint:81`.
- Tocar popular: `on_play_popular` `main.rs:290` -> `Cmd::PlayUris`.

### Home
- `refresh_home` `main.rs:890` monta atalhos e prateleiras. `load_home` `:902` busca recentes e top artistas (falha = prateleira some).
- API: `recently_played` `spotify.rs:440`, `top_artists` `:454`.
- Slint: `HomeView` `ui/home.slint:168`, `ShortcutTile` `:23`, `ShelfSection` `:120`.
- Saudação: `greeting` `main.rs:946`.

### Busca
- Slint: `TopBar` `ui/topbar.slint:25` (`search(q)` a cada digitada, `focus-search` `:35`), `SearchView` `ui/search.slint:25`.
- `app.slint`: `search(q)` navega para `search` (ou `home` se vazio) e chama `root.search(q)`.
- `Cmd::Search` -> `run_search` `main.rs:838` -> `spotify::search` `spotify.rs:283` (10 faixas, só faixas).
- Resposta velha é ignorada comparando `search-query` (`main.rs:850`).

### Barra do player
- Slint: `PlayerBar` `ui/playerbar.slint:104` (`Slider` `:64`, `IconButton` `:5`).
- Atalhos de teclado: `fs` `ui/app.slint:112`.
- Controles: `wire_controls` `main.rs:217` (seek, volume com debounce 150 ms, shuffle, repeat, like) -> `spotify::seek/set_volume/set_shuffle/set_repeat` `spotify.rs:370-389`.
- Play/pause/next/prev: callbacks em `main.rs:177-187` -> `toggle`, `skip` `spotify.rs:358-368`.
- Estado vem do poll: `spotify::now_playing` `spotify.rs:409` -> `apply_now` `main.rs:636`.
- Fila (painel direito): `on_queue_toggled` `main.rs:189`, `load_queue` `main.rs:625`, `spotify::queue` `spotify.rs:404`. Slint: `RightPanel` `ui/rightpanel.slint:44`.

### Menus e dispositivos Connect
- Menu de faixa: `on_track_menu` `main.rs:313`, entradas em `track_entries` `:301`, ação em `on_menu_action` `:331`. Pergunta "está curtida?" em segundo plano (`CheckLiked` -> `mark_menu_liked` `:603`).
- Menu do cabeçalho: `on_header_menu` `main.rs:320`.
- Slint: `show-menu` `ui/app.slint:95`, popup `menu` `:255`.
- Dispositivos: `on_open_devices` / `on_transfer` `main.rs:351-353`, `load_devices` `:615`, `spotify::devices` `spotify.rs:342`, `transfer` `:354`. Slint: `devices-popup` `ui/playerbar.slint:248`, `show-devices` `:130`.
- Escolha do device para tocar: `device_id` `spotify.rs:292` (ativo, senão primeiro Computer).

### Cor do cabeçalho
- `covers::dominant` `covers.rs:51`: miniatura 16x16, ignora preto/branco, limita luminosidade 0.25-0.4 e saturação.
- Resultado chega em `apply_cover` `main.rs:660` e vai para `list-color` / `artist-color` quando a URL bate. Também fica em `COLORS`.
- `open_library` lê de `COLORS` se a capa já veio (`main.rs:438`). Antes disso vale `NEUTRAL` (`main.rs:42`).
- Slint: gradiente em `ui/tracklist.slint:208` e `ui/artist.slint:34-37`. Liked usa roxo fixo `#5038a0`.

### Outros
- Barra de título escura (Windows): `titlebar::darken` `titlebar.rs:5`, chamado em `main.rs:212`.
- Tema: `ui/theme.slint`. Ícones: `ui/icons.slint`. Contêiner de painel: `ui/panel.slint`.
- Capas: `Covers::start` `covers.rs:111`, `fetch` `:73` (só https, limite 5 MB, `catch_unwind` na decodificação). Testes em `covers.rs:86`.

## Pontos de atenção (achados na leitura)

- `main.rs:35-39`: comentário de `LOAD_GEN` ficou preso em cima de `QUEUE_OPEN`. Trocar de lugar.
- `main.rs:500`: `worker` tem ~100 linhas. Extrair o `match cmd` para `handle(cmd, ...)`.
- `main.rs:575`: `thread::sleep(700ms)` no `Transfer` bloqueia o worker (poll e comandos param).
- `main.rs:587`: `sleep(300ms)` após todo comando atrasa o próximo comando.
- `main.rs:445-449` e `:720-739`: `begin_list` não zera `list_count`; álbum nunca o define. Pode mostrar contagem da lista anterior.
- `main.rs:528-583`: `Cmd::Play` e `Cmd::PlayUris` com 1 URI fazem quase o mesmo.
- `spotify.rs:297` e `:347`: tipo do device comparado via `format!("{:?}")`. Frágil.
- `spotify.rs:370-376`: `seek` e `set_volume` passam device `None`, diferente de `toggle`/`skip`.
- `ui/home.slint:7` e `ui/sidebar.slint:8`: dois `Chip`. `ui/playerbar.slint:37` e `ui/tracklist.slint:163`: dois `PlayButton`. Candidatos a componente comum.
- `main.rs:150-214`: `main` tem ~65 linhas. Os `on_*` de play/search/queue (`:176-192`) poderiam ir para uma função `wire_playback`.
