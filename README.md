# Godrify

Cliente de Spotify rápido e leve, feito em Rust com interface [Slint](https://slint.dev).
Projeto pessoal e não oficial. Não é afiliado ao Spotify.

## Estado

Esqueleto da janela (sidebar, conteúdo, barra do player). Ainda não toca nada.

## Plano

1. Esqueleto da UI em Slint. (feito)
2. Prova de conceito: login, tocar uma faixa, medir o tempo de abertura contra o app oficial.
3. Biblioteca, busca e barra do player funcionando.
4. Polimento visual, tela por tela.

## Stack

- UI: Slint
- Áudio: `librespot` (precisa de conta Premium)
- API: `rspotify`

## Rodar

```powershell
cargo run --release
```

Requer Rust e as ferramentas de build do Visual Studio no Windows.
