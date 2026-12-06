# Godrify: progresso de paridade com o Spotify oficial

Fonte única de verdade do loop autônomo. Cada iteração: pegar o primeiro item `[ ]` de "Fila",
um subagente implementa, outro revisa, commit, marcar `[x]` com o hash e a data.

## Regras do loop
- O orquestrador só organiza. Subagentes leem, implementam e revisam.
- Referência visual e medidas: `../godrify-ref/` (fora do repo, nunca commitar). Só medidas e cores, nunca código, CSS ou assets do Spotify.
- Stealth sempre (ver CLAUDE.md). Uma instância do app por vez. Antes de rodar: `Get-Process godrify | Stop-Process -Force` (a porta 8888 fica presa).
- Screenshot: `$env:GODRIFY_SNAPSHOT="<png>"` + stealth-run -Desktop; o app salva e sai (saída 1920x1200 no desktop oculto).
- Tamanho do screenshot: desde ac5c39f a janela ocupa 1280x800 lógicos no -Desktop (escala 1.5, PNG 1920x1200). Antes ficava presa na largura mínima (1356 px) por causa do max-width da busca no topo; screenshots antigos não são comparáveis em largura.
- Vista no screenshot: `$env:GODRIFY_VIEW="liked"` (ou `album:<id>`, `playlist:<id>`, `artist:<id>`) abre essa vista logo após o início, antes do print (`open_test_view`, src/main.rs).
- Conferência cruzada: `~/.claude/scripts/verify.ps1 -Requirements "..." -Repo . -GateOutput "..."` ANTES do commit (lê `git diff HEAD`).
- Gate: build oculto passa, screenshot por PrintWindow comparado com a referência, revisor sem contexto aprova.
- Segredos em `~/.config/godrify/`: nunca abrir nem imprimir.

## Estado (2026-12-05)
- master = origin/master, árvore limpa, 25 commits (último: 3166786 menus).
- Login: imprime a URL no stderr (`src/spotify.rs:138`); o app oficial toca o áudio, Godrify controla via Web API.

## Fila (prioridade de cima para baixo)
- [ ] Checar visualmente os itens [H] da SPEC (sidebar, painel direito, fundo da sidebar #121212 vs #000) contra o app oficial

## Feito
- [x] Ponta a ponta com API real (2026-12-06, ok do usuário): curtidas listam (121), tocar pela lista via Web API reinicia a faixa, barra mostra título/artista/capa/pause/progresso; estado anterior restaurado; hook GODRIFY_PLAYTEST=liked (fccbdee). Falta: tocar uma faixa diferente da atual; 429 no poll de now_playing é engolido
- [x] Artista: barra de ações 56+12/24 (tokens do tema), banner responsivo com GridMath.header-height; hook GODRIFY_VIEW=artist:seed com DRYRUN (3b5d2c5, 2026-12-05). SPEC esgotada para itens possíveis offline sem escopos novos
- [x] Home: padding do card 12->16, espaço vertical entre prateleiras 32->24 (horizontal e gap 8 já certos); volume: tooltip NN% acima do knob com fade .1s/.4s; hook GODRIFY_HOMESEED com DRYRUN (235942f, 2026-12-05). Falta: tooltip só aparece com hover real; card grande (20) não existe
- [x] Cabeçalho de entidade responsivo (altura 186-336, capa 128-232, margem 16-24, linear entre 600 e 1024 px, piso capa+margem+48; src/header.rs) e grade da biblioteca 4/2/1 colunas com padding 16/24; hook GODRIFY_VIEW=album:seed com DRYRUN (0608d02, 2026-12-05). Falta: cabeçalho estreito não fotografado; grade só chega a 2 colunas porque a sidebar não alarga
- [x] Fix: episódio tocando com uri, show e capa (src/podcast.rs playing_episode_row), coração inerte em episódio; erro de load_album/load_show só aparece se a vista ainda é a atual (783bae1, 2026-12-05). Falta: ver com episódio tocando de verdade
- [x] F16 Podcasts: chip Podcasts (GET /me/shows, escopo já existente), página do show com episódios paginados (erro mantém o parcial), tocar episódio por spotify:episode; src/podcast.rs; hook GODRIFY_VIEW=show:<id> e show:seed com DRYRUN (83c4ee8, 2026-12-05). Falta: ver com API real (429), capas reais
- [x] F13 Biblioteca: recolher para 72px (ícone do topo), modos lista/compacto/grade (ícone ao lado de Recents); hooks GODRIFY_LIBVIEW/LIBCOLLAPSED/LIBSEED (só com DRYRUN); fix: janela não fica mais presa na largura mínima (ac5c39f, 2026-12-05). Falta: cliques reais, capas redondas de artista, filtro ativo invisível quando recolhida, modo não persiste
- [x] Fix: álbum pagina faixas além de 50 (até 10 páginas, total do tracks.total); página extra com erro fica com o parcial (2d65874, 2026-12-05)
- [x] F14 Player em tela cheia (overlay na janela, não fullscreen do SO): cor da capa, capa grande, título, "Playing from", controles, progresso, volume; Esc/minimizar fecham; hook GODRIFY_FULLSCREEN=1 (0ca885e, 2026-12-05). Falta: cliques reais; Esc depende do foco
- [x] F15 Modal "Keyboard shortcuts" (Ctrl+/, Esc/×/fundo fecham, atalhos globais bloqueados enquanto aberto); lista única em ui/shortcuts.slint (9fed96f, 2026-12-05). Falta: Ctrl+/ em teclado ABNT2
- [x] F12 Álbum: rodapé com data longa e copyright, "N songs, X min Y sec"; artista: chip "Appears on" buscado só ao clicar (2 páginas); hook GODRIFY_LISTSCROLL (0a43949, 2026-12-05). Falta: ver Appears on com dados reais (API deu 429)
- [x] Fix: capas na lista Songs da busca (SongRow não tinha Image; capas agora pedidas e aplicadas) (ce9dd87, 2026-12-05)
- [x] F11 Busca: card Top result (só em All) e buscas recentes locais em %LOCALAPPDATA%/godrify (teto 10 itens e 64 KB); src/search.rs; hook GODRIFY_RECENTS=seed (a7baad0, 2026-12-05). Falta: hover/×/limpar reais
- [x] F10 Volume: ícone por nível, mudo/restaurar, roda ±5 no slider; src/volume.rs; hook GODRIFY_VOLUME (b6e4075, 2026-12-05). Falta: roda e clique reais
- [x] F9 Ordenar (Title/Album/Date added/Duration, 3 estados) e filtrar dentro da lista; tocar com ordem ativa usa as URIs exibidas (até 100); src/listsort.rs; hooks GODRIFY_LISTSORT/LISTFILTER (717a680, 2026-12-05). Falta: cliques reais, aviso de "sem resultados"
- [x] F8 Mini player: janela 340x340 sempre no topo, capa, título, controles, curtir, progresso; botão na barra; hook GODRIFY_MINI (6ac77c9, 2026-12-05). Falta: clique/fechar reais
- [x] F7 Tocadas recentemente (sem repetidas, coluna "Played") e Mais ouvidas (faixas e artistas, chips de período); prateleira "Your top tracks" na Home; src/feed.rs (2026-12-05)
- [x] F6b "Show all": grade cheia para prateleiras da Home, busca e discografia; colunas = largura/180 (src/grid.rs); hook GODRIFY_VIEW=showall:artist:<id>:<chip> (2026-12-05)
- [x] F6 Discografia: chips Populares/Álbuns/Singles e EPs/Compilações; Populares sem edições repetidas; paginação 10x6 (2026-12-05). EP = single com 4+ faixas (palpite)
- [x] F5 Painel "Tocando agora": capa, artista (seguidores, sem bio/ouvintes mensais: fora da API), próximos 3 da fila; hook GODRIFY_RIGHTPANEL=1|seed (2026-12-05). Falta: ver com música tocando
- [x] F4 Biblioteca: chips Playlists/Álbuns, busca, ordenar (Recentes/A-Z/Criador), álbuns salvos; src/library.rs com testes (2026-12-05). Fora: chip Artistas (escopo user-follow-read), "Adicionados recentemente", grade
- [x] F3 Menu de contexto: já tinha fila, ir para artista/álbum, curtir, copiar link; adicionado share_url + teste (2026-12-05). Submenu "Compartilhar" de verdade ficou de fora
- [x] F2 Busca com categorias (músicas, artistas, álbuns, playlists) + chips de filtro; hook GODRIFY_VIEW=search:<q> (870b0e6, 2026-12-05). Falta: clique no card e play não testados
- [x] F1 Atalhos: espaço, Ctrl/Shift/Alt+setas, Alt+Shift+B, Ctrl+S/R/L/K; hooks GODRIFY_KEYS e GODRIFY_DRYRUN (b290b99, 2026-12-05). Falta: Ctrl+letra em teclado real
- [x] Limpeza: Chip/PlayButton em shared.slint, worker em handle_cmd, device_kind sem Debug (2d03486, ef7084e, 2026-12-05)
- [x] Velocidade 2: device em cache (+retry 1x se morto), poll com teto, seek com debounce (0226049, 2026-12-05)
- [x] Paridade lote D: fontes na escala, raio da biblioteca; scrollbar pulada (ListView do Slint não estiliza) (39e0bc2, 2026-12-05)
- [x] Paridade lote C: cards da Home com hover + play, play na discografia do artista (859d998, 2026-12-05)
- [x] Velocidade: poll com deadline sem sleeps; seek/volume no device ativo; list_count por vista (807c296, 2026-12-05)
- [x] Paridade lote B: easing, sombras, header contínuo (db05809, 2026-12-05)
- [x] Hook GODRIFY_VIEW + faixa de 232px abaixo do header (bb04af2, 2026-12-05)
- [x] Paridade lote A: estados da linha, margem Home, faixa do header, trilho, action bar, chips (5998cba, 2026-12-05)
- [x] Repo privado godrify-ref (SPEC + shots, raw/ fora do git) (2026-12-05)
- [x] Hook GODRIFY_SNAPSHOT (b4006f6, 2026-12-05)
- [x] SPEC de referência (../godrify-ref/SPEC.md, CSS do xpui.spa; JS não minerado) (2026-12-05)
- [x] Verificação: build 0 warnings, app sobe logado sem erros de API (2026-12-05)
- [x] Mapa do projeto: docs/MAPA.md + codegraph (2026-12-05)

## Bloqueios
- Precisam de escopos OAuth novos (novo login seu) e escrevem nos seus dados: editar playlists (criar, adicionar/remover, reordenar, arrastar), seguir artistas/playlists, remover da biblioteca. Esperando ok.
- Impossível pela Web API: letras, atividade de amigos, estatísticas, local files, vídeo/cinema.
- Fila 1ª linha: o teste antigo (PrintWindow) só provou build e login; listar/tocar/barra ficam para o ok abaixo.
- Teste de tocar de verdade e checagem visual [H]: mexem no Spotify oficial do usuário (corta a música). Esperando ok.
- verify.ps1 (Antigravity) quebrado: linha 13 (aviso do git vira erro) e linha 39 (aspas do diff no PS 5.1). Esperando ok para corrigir; revisor Claude cobre.
