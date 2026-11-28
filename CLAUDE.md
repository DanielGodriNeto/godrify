# Godrify: regras para agentes

## Stealth sempre (pedido do usuário)
O usuário joga enquanto o agente trabalha. Nada pode roubar foco, mouse ou teclado.
- Rodar o app: `~/.claude/scripts/stealth-run.ps1 -Path target\debug\godrify.exe -Log <log> -Desktop` (área de trabalho separada) ou sem `-Desktop` (minimizado, sem ativar).
- Builds e comandos: `run_in_background` ou `Start-Process -WindowStyle Hidden` com log.
- **cargo nunca direto pelo Bash tool**: os build scripts e proc-macros são exes de console e abrem janela visível. Use sempre:
  `Start-Process cargo -ArgumentList 'build' -WorkingDirectory <repo> -WindowStyle Hidden -Wait -RedirectStandardOutput <out> -RedirectStandardError <err>`. Os filhos herdam o console oculto e nenhuma janela aparece.
- Login OAuth: não abrir o navegador padrão; usar uma aba de fundo do Claude in Chrome com a URL do login.
- Screenshots: `PrintWindow` pelo handle, nunca trazendo a janela para frente.
- **Nunca** cliques ou teclas reais (SendInput, mouse_event, coordenadas de tela): caem nas janelas do usuário. Testar pela Web API ou por variável de ambiente de teste.
- Uma instância do app por vez: várias instâncias disputam o refresh token em `token.json`.

## Segredos
Nunca imprimir ou abrir `~/.config/godrify/*` (client id/secret, token.json). Varrer o diff antes de commitar.
