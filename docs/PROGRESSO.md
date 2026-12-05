# Godrify: progresso de paridade com o Spotify oficial

Fonte única de verdade do loop autônomo. Cada iteração: pegar o primeiro item `[ ]` de "Fila",
um subagente implementa, outro revisa, commit, marcar `[x]` com o hash e a data.

## Regras do loop
- O orquestrador só organiza. Subagentes leem, implementam e revisam.
- Referência visual e medidas: `../godrify-ref/` (fora do repo, nunca commitar). Só medidas e cores, nunca código, CSS ou assets do Spotify.
- Stealth sempre (ver CLAUDE.md). Uma instância do app por vez. Antes de rodar: `Get-Process godrify | Stop-Process -Force` (a porta 8888 fica presa).
- Screenshot: `$env:GODRIFY_SNAPSHOT="<png>"` + stealth-run -Desktop; o app salva e sai (saída 1356x1200 no desktop oculto).
- Vista no screenshot: `$env:GODRIFY_VIEW="liked"` (ou `album:<id>`, `playlist:<id>`, `artist:<id>`) abre essa vista logo após o início, antes do print (`open_test_view`, src/main.rs).
- Conferência cruzada: `~/.claude/scripts/verify.ps1 -Requirements "..." -Repo . -GateOutput "..."` ANTES do commit (lê `git diff HEAD`).
- Gate: build oculto passa, screenshot por PrintWindow comparado com a referência, revisor sem contexto aprova.
- Segredos em `~/.config/godrify/`: nunca abrir nem imprimir.

## Estado (2026-12-05)
- master = origin/master, árvore limpa, 25 commits (último: 3166786 menus).
- Login: imprime a URL no stderr (`src/spotify.rs:138`); o app oficial toca o áudio, Godrify controla via Web API.

## Fila (prioridade de cima para baixo)
- [ ] Verificar ponta a ponta: curtidas listam, tocar via Web API, barra atualiza (depois do hook de snapshot)
- [ ] Velocidade: tirar `sleep(700ms)` do Transfer (`src/main.rs:575`) e `sleep(300ms)` pós-comando (`:587`) do worker; poll não pode parar
- [ ] Bug: `seek`/`set_volume` usam device `None` (`src/spotify.rs:370,374`); usar `device_id` como toggle/skip
- [ ] Bug: `list_count` vaza da lista anterior em álbum (`src/main.rs:414,445,720`)
- [ ] Paridade lote B (motion/sombra, SPEC #4,7,8) + header escurece até embaixo (sem degrau duro com a faixa de 232px): easing cubic-bezier(.3,0,0,1) nos animate; sombra do menu (y16 b24 + y6 b8); sombra da capa blur 60
- [ ] Paridade lote C (SPEC #3): cards da Home com fundo #181818 e botão play verde que sobe 8px em .2s no hover
- [ ] Velocidade 2: cachear device_id (hoje 1 HTTP extra por seek/volume) e limitar o adiamento do poll (seek sem debounce pode adiar o now_playing durante um arrasto)
- [ ] Paridade lote D: 7 lacunas menores da SPEC §6 (fontes 13/15 fora da escala, raio 6 dos cards, durações 100/200, scrollbar)
- [ ] Checar visualmente os itens [H] da SPEC (sidebar, painel direito, fundo da sidebar #121212 vs #000) contra o app oficial
- [ ] Limpeza: unificar `Chip` (home/sidebar) e `PlayButton` (playerbar/tracklist); extrair `match cmd` do `worker` (`src/main.rs:500`); device type sem `format!("{:?}")`

## Feito
- [x] Hook GODRIFY_VIEW + faixa de 232px abaixo do header (bb04af2, 2026-12-05)
- [x] Paridade lote A: estados da linha, margem Home, faixa do header, trilho, action bar, chips (5998cba, 2026-12-05)
- [x] Repo privado godrify-ref (SPEC + shots, raw/ fora do git) (2026-12-05)
- [x] Hook GODRIFY_SNAPSHOT (b4006f6, 2026-12-05)
- [x] SPEC de referência (../godrify-ref/SPEC.md, CSS do xpui.spa; JS não minerado) (2026-12-05)
- [x] Verificação: build 0 warnings, app sobe logado sem erros de API (2026-12-05)
- [x] Mapa do projeto: docs/MAPA.md + codegraph (2026-12-05)

## Bloqueios
- (vazio)
