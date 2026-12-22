<p align="center"><img src="docs/capa.png" alt="Velvet: vários agentes, uma janela só" width="100%"></p>

# Velvet

O Velvet é um terminal pra Mac feito pra quem trabalha com vários agentes de IA ao mesmo tempo. Você abre o Claude Code, o Codex, o Cursor, o Gemini ou o OpenCode lado a lado, e eles conseguem ver a tela um do outro, trocar mensagem e dividir o trabalho.

É um app nativo, escrito em Rust com o [GPUI](https://www.gpui.rs) (a interface do editor Zed). O navegador que vem dentro usa o WebKit, o mesmo motor do Safari.

**[Instalar](#instalar)** · **[Primeiros 5 minutos](#primeiros-5-minutos)** · **[O que ele faz](#o-que-ele-faz)** · **[Atalhos](#atalhos)** · **[Comandos](#o-comando-velvet)** · **[Problemas comuns](#problemas-comuns)**

## Instalar

Você precisa de um Mac com macOS 14 ou mais novo. O efeito de vidro (Liquid Glass) só aparece do macOS 26 em diante; antes disso, o Velvet usa o desfoque normal do sistema.

**1. O Xcode**, pela App Store. Abra uma vez, aceite os termos e depois rode isto no Terminal, porque a parte gráfica precisa dessa peça e ela não vem junto:

```sh
sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
xcodebuild -downloadComponent MetalToolchain
```

**2. O Rust:**

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

**3. O Velvet:**

```sh
git clone https://github.com/dedsfe/Velvet-mac.git
cd Velvet-mac
./run.sh
```

O script compila, monta o app em `~/Applications/Velvet.app` e abre. A primeira vez demora, porque ele compila todas as dependências. Pra atualizar depois, é `git pull` e `./run.sh` de novo.

> [!WARNING]
> O `run.sh` fecha o Velvet que estiver aberto pra abrir o novo. Salve o que estiver rodando nele antes.

### Extras, só se você for usar

Sem eles o Velvet funciona normalmente. Cada um liga uma função:

| Pra ter | Instale |
|---|---|
| Falar em vez de digitar | `brew install ffmpeg whisper-cpp` e um modelo `ggml-*.bin` em `~/.cache/whisper` |
| Usar pelo celular fora de casa | `brew install cloudflared` |
| Mandar arquivo pro Google Drive | `brew install rclone` |

## Primeiros 5 minutos

1. Aperte <kbd>⌘</kbd> <kbd>T</kbd>, escreva `claude` e dê Enter. O agente abre num painel.
2. Aperte <kbd>⌘</kbd> <kbd>D</kbd> pra dividir a tela e abra outro agente do lado.
3. Peça pro primeiro, em português mesmo:

   > Olha o que o terminal da direita está fazendo e me resume.

4. Agora peça pra ele liderar:

   > Abre mais dois agentes, um cuida do código e o outro dos testes. Divide o trabalho e me avisa quando acabar.

Ele faz isso sozinho, porque todo painel do Velvet tem o comando `velvet`, e os agentes sabem usar.

## O que ele faz

### Os agentes trabalham em equipe

Cada painel sabe quem está do lado. Um agente lê a tela do outro, manda tarefa, espera terminar e junta o resultado.

```mermaid
flowchart LR
    V([Você]) --> L[Líder]
    L -- velvet send --> D[Dev]
    L -- velvet send --> S[Designer]
    D -- velvet post --> C[(#canal)]
    S -- velvet post --> C
    C --> L
```

Os **canais** funcionam como um grupo de conversa: os agentes postam o andamento, respondem em tópicos, mandam arquivos e reagem. Você lê e escreve lá também.

### Um navegador que o agente usa na sua frente

O navegador abre num painel. O agente entra na página, clica, preenche e lê, e você acompanha tudo. Se quiser, dá pra trazer seus logins do Safari ou do Chrome, e nesse caso o agente navega com as suas contas abertas.

### Canvas

<kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>K</kbd> transforma a janela num quadro sem fim. Cada painel vira um cartão, com cabos mostrando quem abriu quem, e dá pra colocar notas, imagens, vídeos e desenho à mão.

### No celular

O Velvet mostra um QR code, você aponta a câmera e passa a ver e responder os painéis pelo celular. Começa desligado, e só entra quem tem o código.

### Voz

<kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>Espaço</kbd> grava, e o texto cai no painel que estava na frente. A transcrição roda no próprio Mac, com o Whisper.

### E mais

- Quanto do seu limite do Claude e do Codex já foi usado.
- Aviso quando um agente termina ou precisa de você.
- Painéis flutuantes, grade, zoom e modo foco.
- Várias áreas de trabalho, uma por projeto.
- Uma lista de problemas: você anota pelo botão de bug, e o agente lê com `velvet issues`.

## Atalhos

| Tecla | O que faz |
|---|---|
| <kbd>⌘</kbd> <kbd>T</kbd> | Terminal novo |
| <kbd>⌘</kbd> <kbd>N</kbd> | Área de trabalho nova |
| <kbd>⌘</kbd> <kbd>D</kbd> | Divide pra direita |
| <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>D</kbd> | Divide pra baixo |
| <kbd>⌘</kbd> <kbd>P</kbd> | Busca qualquer ação |
| <kbd>⌘</kbd> <kbd>1</kbd> a <kbd>9</kbd> | Vai direto pro painel |
| <kbd>⌘</kbd> <kbd>[</kbd> e <kbd>⌘</kbd> <kbd>]</kbd> | Painel anterior e próximo |
| <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>↩</kbd> | Aumenta o painel |
| <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>M</kbd> | Foco, esconde os outros |
| <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>G</kbd> | Arruma em grade |
| <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>K</kbd> | Canvas |
| <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>B</kbd> | Navegador |
| <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>Espaço</kbd> | Microfone |
| <kbd>⌘</kbd> <kbd>B</kbd> | Mostra ou esconde a barra lateral |
| <kbd>⌘</kbd> <kbd>,</kbd> | Ajustes |

Dá pra trocar todos em **Settings › Keyboard shortcuts**, menos <kbd>⌘</kbd> <kbd>1</kbd> a <kbd>9</kbd>.

## O comando `velvet`

Funciona dentro de qualquer painel, pra você e pros agentes:

```sh
velvet who                          # quem está aberto e onde
velvet read right                   # lê a tela do painel da direita
velvet send dev "roda os testes"    # manda uma mensagem pro painel "dev"
velvet wait dev                     # espera ele terminar
velvet new claude --role "testes"   # abre um agente já com uma função
velvet group site me dev            # cria o canal #site
velvet post "#site" "login pronto"  # escreve no canal
velvet web open exemplo.com         # abre o navegador
```

<details>
<summary><b>Mais comandos</b></summary>

| Comando | O que faz |
|---|---|
| `velvet guide` | O guia completo, o mesmo que os agentes recebem |
| `velvet web help` | Tudo que dá pra fazer no navegador |
| `velvet do list` | Todos os botões do app, por comando |
| `velvet canvas arrange` | Organiza o quadro por hierarquia |
| `velvet issues` | Os problemas anotados |
| `velvet celular <arquivo>` | Manda um arquivo pro celular |
| `velvet drive help` | Envio pro Google Drive |

O `velvet drive` **apaga o arquivo do Mac** depois de conferir que ele chegou inteiro. Pra manter a cópia, use `--manter`.

</details>

## O que sai do seu Mac

- Voz, canais e histórico ficam no Mac.
- O acesso pelo celular começa desligado e exige o código do QR. Fora de casa, a conexão passa pela Cloudflare.
- Os agentes conversam com os serviços deles, com a sua conta, igual em qualquer terminal. Pra mostrar seu limite, o Velvet consulta a Anthropic.
- Uma página aberta no navegador pode tentar dar ordens ao agente. Confira antes de deixar ele enviar, comprar ou apagar alguma coisa.

## Problemas comuns

<details>
<summary><b>cargo: command not found</b></summary>

Feche e abra o terminal depois de instalar o Rust.
</details>

<details>
<summary><b>cannot execute tool 'metal' due to missing Metal Toolchain</b></summary>

Faltou a segunda parte do passo 1 da instalação. Rode os dois comandos de lá e tente o `./run.sh` de novo.
</details>

<details>
<summary><b>O microfone não funciona</b></summary>

Confira se o `ffmpeg`, o `whisper-cpp` e o modelo estão instalados, e se o Velvet tem permissão em Ajustes do Sistema › Privacidade e Segurança › Microfone.
</details>

## Por dentro

| Arquivo | O que tem |
|---|---|
| `src/workspace.rs` | A janela: painéis, abas, menus e canvas |
| `src/terminal.rs` | O terminal, em cima do `alacritty_terminal` |
| `src/team.rs` | A equipe: mensagens, canais e o comando `velvet` |
| `src/web.rs`, `src/webagent.rs` | O navegador e o controle dele pelos agentes |
| `src/remote.rs`, `src/remote.html` | O acesso pelo celular |
| `src/voice.rs` | A gravação e a transcrição |
| `src/glass.rs`, `src/overlay.rs` | O vidro e os botões flutuantes |
| `src/keys.rs` | Os atalhos |

Hoje ele roda só no Mac. A versão de Windows ainda está sendo feita, e o plano está no [WINDOWS.md](WINDOWS.md).
