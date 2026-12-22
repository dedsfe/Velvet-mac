# Velvet no Windows

Guia pra quem (pessoa ou Claude) vai portar o Velvet pro Windows.

## Regras
- Trabalhar na branch `windows`, criada a partir de `design-vidro`. Não mexer na `design-vidro` nem na `main`: elas são o Velvet do Mac em uso.
- O que fazer fica nas issues do repositório (etiqueta `windows`). Uma issue por coisa.
- O Mac tem que continuar compilando igual. Código de Windows entra atrás de `#[cfg(target_os = "windows")]` e o de Mac atrás de `#[cfg(target_os = "macos")]`.

## O que já é multiplataforma
- `gpui` 0.2 (interface) tem backend de Windows (DirectX).
- `alacritty_terminal` 0.26 (o terminal em si) roda no Windows com ConPTY.
- Layout, abas, canais/equipe (`team.rs`, mas trocar o socket Unix por named pipe), voz (whisper via HTTP), temas.

## O que é só de Mac (precisa de substituto)
| Arquivo | O que faz no Mac | No Windows |
|---|---|---|
| `src/web.rs`, `src/webagent.rs` | Browser = WKWebView nativo sobre a janela | WebView2 (crate `webview2-com` ou `wry`) |
| `src/glass.rs`, `src/overlay.rs` | Vidro Liquid Glass (NSGlassEffectView) e janelas filhas pros botões | Mica/Acrylic (`DwmSetWindowAttribute`) ou só fundo escuro translúcido no começo |
| `src/menubar.rs` | Mini chat na barra de menus | Ícone na bandeja (tray) |
| `src/cookies.rs` | Puxa logins do Safari/Chrome do Mac | Caminhos do Chrome/Edge no Windows |
| `src/alert.rs` | Som com afplay | `PlaySound` |
| `src/terminal.rs`, `src/team.rs`, `src/remote.rs` | Caminhos `~/Library`, shim do zsh | `%APPDATA%\Velvet`, PowerShell/cmd |
| `run.sh` | Monta o .app | Um `run.ps1` que roda `cargo build --release` |

## Ordem sugerida
1. Compilar no Windows com tudo de Mac desligado por `cfg` (browser e vidro somem, terminal funciona).
2. Terminal + abas + split funcionando com PowerShell.
3. `velvet who/read/send` (equipe) com named pipe.
4. Browser com WebView2.
5. Visual: Mica/Acrylic.

## Cuidados que valem nos dois sistemas
- Não pedir `request_animation_frame` pra coisa que muda devagar (agente trabalhando): usar timer + `window.refresh()`. Já foi o motivo do Velvet esquentar o Mac.
- Medir CPU antes e depois de cada mudança visual.
