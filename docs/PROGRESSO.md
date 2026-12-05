# Godrify: progresso de paridade com o Spotify oficial

Fonte única de verdade do loop autônomo. Cada iteração: pegar o primeiro item `[ ]` de "Fila",
um subagente implementa, outro revisa, commit, marcar `[x]` com o hash e a data.

## Regras do loop
- O orquestrador só organiza. Subagentes leem, implementam e revisam.
- Referência visual e medidas: `../godrify-ref/` (fora do repo, nunca commitar). Só medidas e cores, nunca código, CSS ou assets do Spotify.
- Stealth sempre (ver CLAUDE.md). Uma instância do app por vez. Antes de rodar: `Get-Process godrify | Stop-Process -Force` (a porta 8888 fica presa).
- Gate: build oculto passa, screenshot por PrintWindow comparado com a referência, revisor sem contexto aprova.
- Segredos em `~/.config/godrify/`: nunca abrir nem imprimir.

## Estado (2026-12-05)
- master = origin/master, árvore limpa, 25 commits (último: 3166786 menus).
- Login: imprime a URL no stderr (`src/spotify.rs:138`); o app oficial toca o áudio, Godrify controla via Web API.

## Fila (prioridade de cima para baixo)
- [ ] Verificar ponta a ponta: login, curtidas, tocar, barra atualiza
- [ ] Gerar spec de referência via REA (xpui.spa) em ../godrify-ref/SPEC.md
- [ ] Velocidade: tirar `sleep(700ms)` do Transfer (`src/main.rs:575`) e `sleep(300ms)` pós-comando (`:587`) do worker; poll não pode parar
- [ ] Bug: `seek`/`set_volume` usam device `None` (`src/spotify.rs:370,374`); usar `device_id` como toggle/skip
- [ ] Bug: `list_count` vaza da lista anterior em álbum (`src/main.rs:414,445,720`)
- [ ] (preenchido a partir da SPEC: lacunas de paridade ordenadas por impacto)
- [ ] Limpeza: unificar `Chip` (home/sidebar) e `PlayButton` (playerbar/tracklist); extrair `match cmd` do `worker` (`src/main.rs:500`); device type sem `format!("{:?}")`

## Feito
- [x] Mapa do projeto: docs/MAPA.md + codegraph (2026-12-05)

## Bloqueios
- (vazio)
