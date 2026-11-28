[English](README.md) | Português

# Godrify

Cliente desktop em Rust (Slint) que controla o Spotify, com visual inspirado no app oficial.

## Estado

Funciona hoje:

- Login (OAuth PKCE).
- Lista de Músicas Curtidas (50 primeiras).
- Tocar uma faixa, play/pause, próxima e anterior.
- Barra "tocando agora".

Em andamento: playlists, busca, fila, volume e seek.

## Como funciona

O áudio toca no app oficial do Spotify, que precisa estar aberto. A conta precisa ser Premium. O Godrify controla a reprodução pela Web API.

Tentamos o `librespot` para tocar o áudio direto no Godrify. O Spotify bloqueia isso com `error audio key` nesta conta.

```mermaid
flowchart LR
    UI["Godrify UI (Slint)"] --> W["Worker thread"]
    W --> API["Spotify Web API"]
    API --> APP["App oficial do Spotify (toca o áudio)"]
```

## Como rodar

1. Crie um app em https://developer.spotify.com/dashboard com o redirect URI `http://127.0.0.1:8888/callback`.
2. Salve o Client ID em `~/.config/godrify/spotify_client_id.txt`.
3. Rode:

```sh
cargo run
```

Na primeira vez, o app abre o login no navegador. O token fica em `~/.config/godrify/token.json`.

O app está em modo de desenvolvimento no Spotify, então aceita até 5 usuários.

## Licença

GPL-3.0. Veja [LICENSE](LICENSE). O Slint é usado sob a licença GPL-3.0.

> Nota: projeto independente, sem relação com o Spotify. Nenhum asset ou marca do Spotify é incluído.
