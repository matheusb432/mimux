# Mimux

[English](README.md) · **Português (Brasil)**

O Mimux é um **ambiente de desenvolvimento com agentes no terminal** (ADE). Rode o Claude Code ou o Codex nos terminais dos seus projetos, no computador, e abra as mesmas sessões no celular para acompanhar um build, responder a um pedido de permissão ou enviar um commit.

Ele roda na sua máquina, com o seu usuário, e não pede nenhuma conta do Mimux.

[Instalar](#instale-no-computador) · [Parear o celular](#pareie-o-celular) · [Como funciona](docs/architecture.md) · [Todos os guias](docs/README.md)

![No celular, uma sessão do Claude Code pede para reverter uma versão, recebe a aprovação pela Home e continua no computador](docs/demo/videos/pt-BR/mimux.webp)

Os guias, o aplicativo de desktop e os comandos estão em inglês. O app no celular e no navegador tem versão em português.

## Diferenças para o tmux por SSH

Você pode continuar com o tmux. Se escolher o tmux na configuração, o Mimux usa o seu servidor tmux normal: as sessões que você já tem aparecem no app, e as que você inicia no Mimux aparecem no `tmux ls`. Além disso:

- A Home mostra quais agentes estão trabalhando, esperando você ou prontos, em todos os seus projetos. Dá para permitir ou negar ali mesmo um pedido de permissão do Claude Code, sem abrir o terminal dele.
- O celular recebe uma notificação quando uma sessão precisa de você e ninguém está olhando para ela.
- O terminal no celular tem uma fileira de teclas com Esc, Tab, Ctrl e setas, além de botões que você posiciona, como um para `git push`. Você também pode navegar pelos arquivos, visualizá-los e enviar novos.
- Agentes podem iniciar outros agentes. Um agente no projeto do seu app pode pedir a outro, no projeto de ferramentas, que conserte o instalador, ler a resposta e conferir o resultado.

<p>
  <img src="docs/demo/home.pt-BR.png" width="280" alt="O Mimux com um pedido para rodar cargo test e dois projetos com atividade de agentes">
  <img src="docs/demo/terminal.png" width="280" alt="Um terminal no celular com o código e os arquivos do mesmo projeto de exemplo">
</p>

## Veja em ação

**Dê um push pelo celular.** Confira o que está pronto, abra um shell ao lado do agente e use um atalho seu para o `git push`. O [guia dos controles](docs/phone-controls.md) mostra como configurar cada botão.

![No celular, a pessoa confere um commit no gtl, abre um shell avulso, executa git push com um atalho e volta ao Claude Code](docs/demo/videos/pt-BR/controls.webp)

**Orquestre agentes entre projetos.** O agente de um app pede a outro projeto o conserto do instalador e confere o resultado. O [guia de orquestração](docs/agent-orchestration.md) explica cada passo.

![No computador, o agente do projeto Orbit inicia um agente no projeto Forge, que conserta o instalador depois de uma aprovação](docs/demo/videos/pt-BR/agents.webp)

## Instale no computador

Você precisa de Linux (x86-64 ou ARM64) com systemd ou de Windows 11 (x86-64). No macOS, [compile a partir do código](docs/platform-installation.md#building-from-source).

No Linux, instale antes um gerenciador de sessões. Ele mantém os terminais rodando quando o Mimux reinicia e permite que o Mimux veja o que os agentes estão fazendo. A configuração recomenda o [herdr-core](docs/platform-installation.md#phone-and-desktop-prerequisites), que também abre o Git, as tarefas e um shell avulso dentro da mesma aba, como nos vídeos. Se você já usa o tmux no dia a dia, fique com ele. No Windows, os terminais são shells simples que terminam quando o Mimux para, sem atividade de agentes nem notificações.

Rode o instalador dentro da pasta de um projeto, com o seu usuário normal.

**Linux**

```sh
curl -fsSL https://github.com/matheusb432/mimux/releases/latest/download/install.sh -o /tmp/mimux-install.sh
bash /tmp/mimux-install.sh
```

**Windows 11**, no PowerShell

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
curl.exe -fsSL https://github.com/matheusb432/mimux/releases/latest/download/install.ps1 -o "$env:TEMP\mimux-install.ps1"
& "$env:TEMP\mimux-install.ps1"
```

No Linux, o instalador pergunta como rodar os terminais e se deve adicionar a pasta atual como seu primeiro projeto. Se ele avisar que `~/.local/bin` não está no `PATH`, adicione. Depois, inicie o Mimux e abra-o no navegador:

```sh
mimux connect
```

Para explorar com projetos de exemplo, rode `mimux demo` e abra o link que ele mostra. Ctrl+C encerra a demonstração e apaga os dados dela. A demonstração ainda não funciona no Windows.

Se o computador for um servidor que você só acessa por SSH, rode `loginctl enable-linger` uma vez para que o Mimux e os terminais continuem rodando depois que você sair.

O [guia de instalação](docs/release-installation.md) explica os checksums, a instalação sem internet e os aplicativos opcionais de desktop para Linux.

## Pareie o celular

O celular chega ao computador pelo [Tailscale](https://tailscale.com/download), uma rede privada entre os seus próprios dispositivos. O Mimux nunca abre um endereço público. Use o Chrome no Android ou um iPhone atualizado.

1. Instale o Tailscale nos dois dispositivos e entre na mesma rede. Nas configurações de DNS do Tailscale, ative [MagicDNS e certificados HTTPS](docs/tailscale-access.md#prerequisites). No Linux, permita que o seu usuário gerencie o Tailscale:

   ```sh
   sudo tailscale set --operator=$USER
   ```

2. Dê ao Mimux um endereço HTTPS privado e gere um código de pareamento.

   ```sh
   mimux tailscale enable
   mimux connect
   ```

3. Leia o QR code com o celular. Toque em **Copiar código**, adicione o Mimux à tela inicial do celular, abra-o pelo novo ícone e toque em **Colar código**. O navegador e o app da tela inicial são pareados separadamente; se você continuar no navegador, rode `mimux pair` para gerar outro código.

4. Toque no seu projeto para abrir o terminal dele. Se a lista estiver vazia, escolha **Adicionar projeto** e informe a pasta no computador.

Se a página carregar, mas o terminal continuar vazio, o firewall do computador provavelmente está bloqueando a porta UDP 7681. Com o ufw, rode `sudo ufw allow in on tailscale0 to any port 7681 proto udp`. No Windows, use a [regra de firewall](docs/platform-installation.md#platform-differences) que o instalador mostra. Para qualquer outro problema, `mimux doctor` verifica a instalação e diz como corrigir cada item.

Você também pode usar [o seu próprio endereço HTTPS](docs/connections.md#your-own-https-address) no lugar do Tailscale.

## Conecte seus agentes

```sh
mimux agents install
```

Com isso, o Mimux mostra o que o Claude Code e o Codex estão fazendo, e eles ganham ferramentas para trabalhar com terminais e tarefas. O comando adiciona hooks e servidores MCP às configurações deles; use `--dry-run` para ver as mudanças antes. Depois, reinicie os agentes que estiverem rodando. O Codex pede que você confie nos novos hooks.

Para receber notificações, abra **Configurações → Sistema** no app da tela inicial e ative **Notificações push neste dispositivo**.

## As outras partes

| Parte | O que faz |
| --- | --- |
| [gtl](docs/git/git-workflows.md) | Mostra, commita e envia mudanças do Git em todos os seus projetos |
| [pwf](docs/tasks/tasks.md) | Guarda tarefas em arquivos Markdown que você e seus agentes podem ler e atualizar |
| [mimux-gui](docs/gui.md) | Um terminal nativo para Linux com as mesmas sessões e uma janela suspensa opcional no [GNOME](docs/gui/quake.md#mimux-shell) |
| [Mimo](docs/pet.md) | Um mascote de desktop para Linux que reage aos seus agentes |
| [App para ligar computadores](docs/android.md) | Transforma um celular antigo com Android 8.1 ou 9, em casa, em um botão que liga seus computadores |

O gtl e o pwf vêm com o Mimux. Os aplicativos de desktop para Linux precisam de `--desktop` ao rodar o instalador. O app para ligar computadores é compilado a partir do código.

## Segurança

**Um dispositivo pareado pode executar comandos como você e ler seus arquivos.** Não compartilhe links, códigos nem QR codes de pareamento. Cada código funciona uma vez e expira em 15 minutos. Se perder o celular, revogue o acesso dele em **Configurações → Conexões**. Veja o [modelo de segurança](docs/security-model.md), [o que o Mimux envia para fora do seu computador](docs/outbound-traffic.md) e [como relatar um problema](SECURITY.md).

## Inicie no login, atualize ou desinstale

- `mimux autostart enable` inicia o Mimux quando você faz login. `mimux down` e `mimux up` param e iniciam o Mimux.
- `mimux update` instala a versão mais recente e reinicia o servidor. Os shells simples terminam, então salve seu trabalho antes. Se você compilou a partir do código, rode `mimux down`, `just install cli`, `mimux setup` e `mimux up` na cópia atualizada.
- `mimux uninstall --dry-run` mostra o que seria removido. [`mimux uninstall`](docs/platform-installation.md#uninstalling) remove o serviço, o endereço do Tailscale e os hooks dos agentes. Ele mantém seus dados e mostra quais arquivos do programa apagar.

## Contribuição e licença

Veja o [CONTRIBUTING.md](CONTRIBUTING.md) para compilar e testar o Mimux. Ele está disponível sob a [licença MIT](LICENSE).

Claude e Anthropic, OpenAI e Codex, e Ghostty são marcas de seus respectivos donos. O Mimux é independente e não tem vínculo com eles.
