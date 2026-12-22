//! The Velvet window: signature splash, black chrome, a glass sidebar that slides,
//! glass menus, the agent dock, and workspaces of panes that split, stack, float,
//! minimize to a pill and dock back.

use std::{path::{Path, PathBuf}, rc::Rc, time::{Duration, Instant}};

use gpui::{
    canvas, div, point, prelude::*, px, svg, AnimationExt, App, Bounds, ClickEvent, ClipboardItem, Context, DispatchPhase,
    Entity, FillOptions, FillRule, FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ExternalPaths, MouseUpEvent, ObjectFit, PathBuilder, PathPromptOptions, PathStyle, Pixels, Point, Render, SharedString, Subscription, Window,
};

use crate::{
    alert,
    issues,
    config::Config,
    glass,
    keys,
    remote,
    restore,
    layout::{Dir, Divider, Node},
    signature::Signature,
    terminal::{is_image, TerminalEvent, TerminalView, OCCLUDE},
    theme,
    transcript,
    usage::{self, Usage},
    voice::{self, Voice},
    web::{self, WebView},
    whatsapp,
};

const TITLEBAR_H: f32 = 56.0;
/// Tabs on top (Arc's horizontal mode): the strip under the title bar.
/// The tab strip is a capsule.
const TAB_R: f32 = 21.0;
/// The `editing` id of the top bar's address field (no pane has it).
// Not u64::MAX - 1: that's the canvas's "Novo agente" field (Enter there used to search Google).
const ADDR_EDIT: u64 = u64::MAX - 3;
const SIDEBAR_X: f32 = 12.0;
const SIDEBAR_W: f32 = 256.0;
const SIDEBAR_R: f32 = 26.0;
const MENU_R: f32 = 18.0;
const GAP: f32 = 24.0;
const SIDEBAR_MS: f32 = 300.0;
const MENU_MS: f32 = 190.0;

const SPLASH_DRAW: f32 = 1.35;
const SPLASH_HOLD: f32 = 1.75;
const SPLASH_END: f32 = 2.45;
const UI_FONT: &str = ".SystemUIFont";

const ROW_H: f32 = 30.0;
const PAL_ROW_H: f32 = 42.0;
const PAL_ROWS: usize = 9;
const PLUS_W: f32 = 300.0;
const PAL_W: f32 = 640.0;
/// One button alone in its pill (the sidebar, the palette), Safari style.
const PILL_A_W: f32 = 44.0;
const PILL_B_W: f32 = 83.0;
const PILL_X: f32 = 202.0;
const PILL_R_W: f32 = 224.0; // +34: the download button
/// With the tabs on top the pills sit right after the traffic lights (Safari's compact row).
const PILL_X_TOP: f32 = 84.0;
/// The row of tabs under the toolbar (Safari: shown once there are two or more).
const TABROW_H: f32 = 36.0;
/// A tab inside the address field: its height, inset 3 pt from the field's edge (concentric corners).
const TAB_IN_H: f32 = 34.0;

thread_local! {
    /// The first pill's width: with the tabs on top it also holds the workspace's name (Safari's
    /// tab-group button), so it grows with it. Set each frame by render.
    static PILL0_W: std::cell::Cell<f32> = const { std::cell::Cell::new(PILL_A_W) };
}

fn pill0_w() -> f32 {
    PILL0_W.with(|c| c.get())
}

/// Where the field can go: from after the left pills to before the right one.
fn addr_span(vp: gpui::Size<Pixels>) -> (f32, f32) {
    let left = PILL_X_TOP + pill0_w() + PILL_GAP + PILL_A_W + PILL_GAP + PILL_B_W + 14.0;
    (left, f32::from(vp.width) - 10.0 - PILL_R_W - 14.0)
}

/// What you type in the address field that means an agent, not a site.
fn agent_alias(w: &str) -> Option<usize> {
    Some(match w {
        "claude" | "claude code" | "cc" => 0,
        "codex" | "openai" | "gpt" | "chatgpt" => 1,
        "cursor" | "cursor-agent" => 2,
        "opencode" => 3,
        "gemini" => 4,
        _ => return None,
    })
}

/// A bare word that's a program you have installed (agy, htop…).
fn is_program(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && installed(w)
}

/// The address field holds a command (an agent or a program), so no site suggestion applies.
fn addr_is_command(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    let first = t.split_whitespace().next().unwrap_or("");
    agent_alias(&t).is_some() || agent_alias(first).is_some() || is_program(first)
}

/// Safari's address field: centered in the window, as wide as the pills on each side allow.
fn addr_bounds(vp: gpui::Size<Pixels>) -> Bounds<Pixels> {
    let vw = f32::from(vp.width);
    let left = addr_span(vp).0;
    let right = vw - 10.0 - PILL_R_W - 14.0;
    let w = (vw * 0.44).clamp(300.0, 680.0);
    let x = (vw / 2.0 - w / 2.0).max(left);
    let w = (right - x).min(w).max(160.0);
    Bounds::new(point(px(x), px(7.)), gpui::size(px(w), px(PILL_H)))
}

const PILL_GAP: f32 = 8.0;

/// The toolbar's pills, each its own piece of glass: (where, what's in it: overlay_content's slot).
/// Sidebar | palette | back·forward on the left, the actions on the right.
fn top_pills(vp: gpui::Size<Pixels>, x: f32) -> [(Bounds<Pixels>, usize); 4] {
    let b = |x: f32, w: f32| Bounds::new(point(px(x), px(7.)), gpui::size(px(w), px(PILL_H)));
    [
        (b(x, pill0_w()), 0),
        (b(x + pill0_w() + PILL_GAP, PILL_A_W), 10),
        (b(x + pill0_w() + PILL_GAP + PILL_A_W + PILL_GAP, PILL_B_W), 1),
        (Bounds::new(point(vp.width - px(10. + PILL_R_W), px(7.)), gpui::size(px(PILL_R_W), px(PILL_H))), 2),
    ]
}
const PILL_H: f32 = 42.0;
/// The dock is a pill like the toolbar's: same height, same glass.
const DOCK_H: f32 = PILL_H;
const HEAD_H: f32 = 32.0;
/// A page's floating button pill: height, and how far in from the corner.
const PILL_HH: f32 = 34.0;
const PILL_IN: f32 = 10.0;
const PILL_W: f32 = 178.0;
/// How far down a page the mouse calls its pill, how long it lingers, how fast it fades.
/// How close the mouse comes to the pill's spot before it shows.
const PILL_REACH: f32 = 28.0;
const PILL_INTRO_MS: u64 = 2200;
const PILL_LINGER_MS: u64 = 450;
const PILL_FADE: f32 = 0.16;
const BOTTOM: f32 = 64.0;
const MINI_W: f32 = 138.0;
const USAGE_W: f32 = 252.0;

/// Dock: [palette][mic] | one chip per visible agent | [+]. Same 28 pt buttons and
/// 35 pt height as the title pills, 4 pt apart.
fn dock_w(chips: usize, c: &Config) -> f32 {
    // Same buttons as the toolbar (36 pt, 4 apart): bug, mic | agents… | +. Each part can be
    // turned off in the settings; with all off the dock is gone (0).
    let n = c.dock_bug as usize + c.dock_mic as usize + if c.dock_agents { chips + 1 } else { 0 };
    if n == 0 {
        return 0.0;
    }
    let sep = if (c.dock_bug || c.dock_mic) && c.dock_agents { 5.0 } else { 0.0 };
    8.0 + 36.0 * n as f32 + 4.0 * (n - 1) as f32 + sep
}

/// Center of chip `i`, from the dock's left edge.
fn chip_x(i: usize, c: &Config) -> f32 {
    let before = c.dock_bug as usize + c.dock_mic as usize;
    let sep = if before > 0 { 5.0 } else { 0.0 };
    3.0 + 40.0 * (before + i) as f32 + sep + 18.0
}

const AGENTS_W: f32 = 228.0;
const ACCOUNTS_W: f32 = 280.0;
const ACCOUNT_H: f32 = 40.0;

const STRIP_H: f32 = 66.0;

struct Agent {
    name: &'static str,
    icon: &'static str,
    cmd: &'static str,
    color: u32,
    setup: &'static str,
}

const AGENTS: [Agent; 5] = [
    Agent { name: "Claude Code", icon: "brand-claude", cmd: "claude", color: 0xd97757ff, setup: "curl -fsSL https://claude.ai/install.sh | bash" },
    Agent { name: "Codex", icon: "brand-codex", cmd: "codex", color: 0xf2f2f2ff, setup: "npm install -g @openai/codex" },
    Agent { name: "Cursor", icon: "brand-cursor", cmd: "cursor-agent", color: 0xf2f2f2ff, setup: "curl https://cursor.com/install -fsS | bash" },
    Agent { name: "OpenCode", icon: "brand-opencode", cmd: "opencode", color: 0xf2f2f2ff, setup: "curl -fsSL https://opencode.ai/install | bash" },
    Agent { name: "Gemini", icon: "brand-gemini", cmd: "gemini", color: 0x8db4ffff, setup: "npm install -g @google/gemini-cli" },
];

struct Template {
    name: &'static str,
    icon: &'static str,
    cmd: &'static str,
}

const TEMPLATES: [Template; 5] = [
    Template { name: "Next.js app", icon: "code", cmd: "npx create-next-app@latest {} && cd {}" },
    Template { name: "Vite + React", icon: "sparkle", cmd: "npm create vite@latest {} -- --template react-ts && cd {} && npm install" },
    Template { name: "Rust binary", icon: "box", cmd: "cargo new {} && cd {}" },
    Template { name: "Swift package", icon: "aperture", cmd: "mkdir {} && cd {} && swift package init --type executable" },
    Template { name: "Empty folder", icon: "folder", cmd: "mkdir {} && cd {} && git init -q" },
];

/// Logged in, not just installed: each CLI keeps its login somewhere different.
fn connected(a: usize) -> bool {
    let h = home();
    let nonempty = |p: PathBuf| std::fs::metadata(p).is_ok_and(|m| m.len() > 2);
    match AGENTS[a].cmd {
        "claude" => true,
        "codex" => nonempty(std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| h.join(".codex")).join("auth.json")) || std::env::var("OPENAI_API_KEY").is_ok(),
        "cursor-agent" => {
            std::env::var("CURSOR_API_KEY").is_ok()
                || nonempty(h.join(".config/cursor/auth.json"))
                || std::process::Command::new("/usr/bin/security").args(["find-generic-password", "-s", "cursor-access-token"]).output().is_ok_and(|o| o.status.success())
        }
        "opencode" => nonempty(h.join(".local/share/opencode/auth.json")),
        "gemini" => nonempty(h.join(".gemini/oauth_creds.json")) || std::env::var("GEMINI_API_KEY").is_ok(),
        _ => true,
    }
}

/// One login of an agent CLI: its config folder (CLAUDE_CONFIG_DIR / CODEX_HOME).
#[derive(Clone)]
struct Account {
    dir: PathBuf,
    /// "Main", "conta2", "trabalho"…
    folder: String,
    /// The email it's logged in with, when the CLI wrote it down.
    email: String,
}

/// Does this agent keep its login in a folder we can point it at?
fn has_accounts(a: usize) -> bool {
    matches!(AGENTS[a].cmd, "claude" | "codex")
}

fn claude_email(json: PathBuf) -> String {
    std::fs::read_to_string(json)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["oauthAccount"]["emailAddress"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Every account folder of an agent on this Mac, the default one first.
fn accounts_of(a: usize) -> Vec<Account> {
    let h = home();
    let (base, nest) = match AGENTS[a].cmd {
        "claude" => (".claude", Some(h.join(".claude-contas"))),
        "codex" => (".codex", Some(h.join(".codex-contas"))),
        _ => return vec![],
    };
    let mut dirs: Vec<PathBuf> = vec![h.join(base)];
    let mut extra: Vec<PathBuf> = std::fs::read_dir(&h)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&format!("{base}-")) && !n.ends_with(".lock") && n != ".claude-contas" && n != ".codex-contas"))
        .collect();
    if let Some(n) = nest {
        extra.extend(std::fs::read_dir(n).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    }
    extra.sort();
    dirs.extend(extra);
    let all: Vec<Account> = dirs
        .into_iter()
        .filter(|d| d.is_dir())
        .map(|d| {
            let email = match AGENTS[a].cmd {
                // The default Claude login lives in ~/.claude.json, the others inside their folder.
                "claude" if d == h.join(".claude") => claude_email(h.join(".claude.json")),
                "claude" => claude_email(d.join(".claude.json")),
                _ => String::new(),
            };
            Account { folder: usage::account_label(&d), dir: d, email }
        })
        .collect();
    dedupe_accounts(all)
}

/// One row per email: several folders logged into the same account show once.
/// Main wins, then a named folder ("trabalho") over a generic one ("conta4").
fn dedupe_accounts(all: Vec<Account>) -> Vec<Account> {
    let rank = |a: &Account| {
        let generic = a.folder.strip_prefix("conta").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if a.folder == "Main" { 0 } else if generic { 2 } else { 1 }
    };
    let mut out: Vec<Account> = Vec::new();
    for acc in all {
        if acc.email.is_empty() {
            out.push(acc);
            continue;
        }
        match out.iter().position(|o| o.email.eq_ignore_ascii_case(&acc.email)) {
            Some(i) if rank(&acc) < rank(&out[i]) => out[i] = acc,
            Some(_) => {}
            None => out.push(acc),
        }
    }
    out
}

/// What a pane is running and under which account (CLAUDE_CONFIG_DIR / CODEX_HOME).
#[derive(Clone, PartialEq)]
struct Source {
    agent: usize,
    dir: PathBuf,
}

fn source_of(args: &[String], env: &[(String, String)]) -> Option<Source> {
    let a = args.iter().take(3).find_map(|arg| {
        let base = arg.rsplit('/').next().unwrap_or(arg);
        AGENTS.iter().position(|ag| base == ag.cmd || base.starts_with(&format!("{}-", ag.cmd)) && ag.cmd != "cursor-agent")
    })?;
    let var = |k: &str| env.iter().find(|e| e.0 == k).map(|e| PathBuf::from(&e.1));
    let dir = match AGENTS[a].cmd {
        "claude" => var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home().join(".claude")),
        "codex" => var("CODEX_HOME").unwrap_or_else(|| home().join(".codex")),
        _ => PathBuf::new(),
    };
    Some(Source { agent: a, dir })
}

#[derive(Clone)]
enum Meter {
    Claude(Usage, Option<usage::Limits>),
    Codex(usage::Codex),
    Nothing,
}

#[derive(Clone)]
struct Card {
    src: Source,
    meter: Meter,
}

fn card_height(c: &Card) -> f32 {
    // Header (34) + its line (13) + the meters.
    47.0 + match &c.meter {
        Meter::Claude(_, None) => 62.0 + 54.0,
        Meter::Claude(_, _) => 60.0 * 2.0,
        Meter::Codex(x) => 56.0 * (x.primary.is_some() as usize + x.secondary.is_some() as usize).max(1) as f32,
        Meter::Nothing => 26.0,
    }
}

/// The card for one pane: header + its meters + a little breathing room.
fn usage_height(card: Option<&Card>) -> f32 {
    12.0 + card.map(card_height).unwrap_or(24.0 + 26.0) + 14.0
}

/// One button in the dock: an agent running in a pane you can see.
#[derive(Clone, PartialEq)]
struct Chip {
    pane: u64,
    src: Source,
}

/// Percent of the plan used, the number the chip's ring shows.
fn used_pct(m: &Meter) -> Option<f64> {
    match m {
        Meter::Claude(_, Some(l)) => l.five.map(|f| f.0),
        Meter::Codex(x) => x.primary.map(|p| p.0),
        _ => None,
    }
}

fn level_color(pct: f64) -> Hsla {
    if pct >= 90.0 { theme::rec() } else if pct >= 75.0 { theme::attention() } else { gpui::hsla(0., 0., 0.94, 1.) }
}

fn installed(cmd: &str) -> bool {
    let h = home();
    let dirs = [h.join(".local/bin"), h.join(".opencode/bin"), h.join(".bun/bin"), h.join(".npm-global/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    dirs.iter().any(|d| d.join(cmd).exists())
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Menu {
    None,
    Plus,
    Palette,
    Templates,
    Hosts,
    /// Double-click / right-click on a terminal in the sidebar.
    Session(u64),
    Settings,
    /// Settings › Keyboard shortcuts.
    Keys,
    /// The dock's +: start an agent.
    Agents,
    /// Which login to start agent #n with.
    Accounts(usize),
    /// Settings › pick a sound. false = when it finishes, true = when it needs you.
    Sounds(bool),
    /// A channel, Slack style (which one: `Velvet::chan`).
    Channel,
    /// The tab strip's group button: every workspace, pick one.
    Groups,
    /// The dock's bug: write down a problem you found (agents read the list).
    Issues,
    /// The toolbar's download button: what the browser saved to ~/Downloads.
    Downloads,
}

/// Something a file can be thrown at: a terminal, or a WhatsApp favorite.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Target {
    Term(u64),
    Chat(usize),
    /// Your phone, through the remote control page (it offers to save the file).
    Phone,
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    ToggleMenu(Menu),
    /// The mouse went over palette row N: it becomes the selected one (one highlight, not two).
    PalSel(usize),
    Bell,
    Dock(usize),
    NewTerminal,
    NewWorkspace,
    Split(Dir),
    AddProject,
    Agent(usize),
    Project(usize),
    Template(usize),
    Host(usize),
    Browser,
    Editor,
    EditLabel,
    Worktree,
    Restore(u64),
    /// Only the pane you're on stays; the rest of the grid goes to pills (again: they come back).
    FocusOnly,
    /// The endless board (again: back to the grid).
    Canvas,
    /// Mouse entered (true) or left (false) dock chip #n.
    Usage(usize, bool),
    /// A dock chip: jump to the pane it stands for.
    Focus(u64),
    /// A command the palette worked out from what you typed (`Velvet::smart`).
    Smart(usize),
    /// Start agent #a logged in as account #i of the list on screen.
    AgentAs(usize, usize),
    /// A fresh folder for agent #a, opened so you can log in with another account.
    AddAccount(usize),
    RefreshUsage,
    Rename,
    /// The current workspace's name, edited in the address field.
    RenameWs,
    /// The current workspace's icon (index in WS_ICONS).
    WsIcon(usize),
    /// The browser in front: back (-1), forward (1), reload (0).
    WebNav(i32),
    Float,
    Zoom,
    /// Browser mode on the page in front (or the one already in it).
    Browse,
    ToggleSidebar,
    Next,
    Prev,
    Close,
    Clear,
    Copy,
    Fullscreen,
    /// Mole (mole.fit): clean, analyze and uninstall to free the disk. Installs it with brew if needed.
    FixStorage,
    Voice,
    Attach,
    Shots,
    Grid,
    /// Sidebar menu: act on this session (not necessarily the active one).
    RenameId(u64),
    CloseId(u64),
    FloatId(u64),
    /// Put this session beside the pane you were looking at: dir + after (right/below).
    Place(u64, Dir, bool),
    CopyCount(i32),
    MicHold(bool),
    Notify(bool),
    /// Settings: show/hide a part of the bottom dock (0 bug, 1 mic, 2 agents).
    DockItem(u8),
    /// Tabs across the top (true) or in the sidebar.
    TabsTop(bool),
    /// Background: "black", "glass", "white" or "photo".
    Backdrop(&'static str),
    PickPhoto,
    /// Set (and preview) a sound: (needs-you slot?, name; "None" = silent).
    Sound(bool, &'static str),
    /// Channels: open #n, open/close a thread, react, pick a reaction, put an emoji in the
    /// message, show the emoji row, attach files, drop attachment n, take @suggestion n,
    /// send, open message m's file n.
    ChanOpen(usize),
    ChanThread(Option<u64>),
    ChanReact(u64, &'static str),
    ChanReactPick(u64),
    ChanEmoji(&'static str),
    ChanEmojiRow,
    ChanAttach,
    ChanUnattach(usize),
    ChanMention(usize),
    ChanSend,
    ChanFile(u64, usize),
    /// Channel admin: edit name (true) / description (false), open the add list, add pane,
    /// start a new agent #a on it, take a pane out, delete (asks once), make a new channel.
    ChanEdit(bool),
    ChanAddPick,
    ChanAddPane(u64),
    ChanNewAgent(usize),
    ChanKick(u64),
    ChanDelete,
    ChanCreate,
    /// Press on the header (false) or the corner (true) of the loose channel window, the
    /// mouse moving while held, let go; a click inside it (typing goes there).
    ChanGrab(bool),
    /// The page pill's buttons: 0 grab (drag the page), 1 browser mode, 2 close, 3 minimize, 4 zoom / dock.
    Pill(u8),
    ChanDragMove,
    ChanDragEnd,
    ChanFocus,
    /// Put the channel back beside the sidebar.
    ChanDock,
    /// Menu-bar mini chat: show channel #n, close it.
    MiniChan(usize),
    MiniClose,
    /// Take the channel out of Velvet into a window of its own.
    ChanPopOut,
    Remote(bool),
    Tunnel(bool),
    RemoteReset,
    VoiceDown,
    VoiceUp,
    WaPair,
    WaForget,
    WaSearch,
    WaAdd(usize),
    WaRemove(usize),
    /// Start listening for the new keys of shortcut #n.
    Rebind(usize),
    /// Issues: save what's typed / mark #n fixed.
    IssueSave,
    IssueDone(usize),
    /// Downloads: show #n (newest first) in the Finder / forget the finished ones.
    RevealDownload(usize),
    ClearDownloads,
    ResetBinds,
    FontSize(i32),
}

/// The changeable shortcut behind an action, if it has one (menus show it as the hint).
fn bind_of(a: &Action) -> Option<usize> {
    keys::index(match a {
        Action::NewTerminal => "new_terminal",
        Action::NewWorkspace => "new_workspace",
        Action::Split(Dir::Row) => "split_right",
        Action::Split(Dir::Col) => "split_down",
        Action::Close | Action::CloseId(_) => "close",
        Action::Next => "next",
        Action::Prev => "prev",
        Action::Zoom => "zoom",
        Action::FocusOnly => "focus_only",
        Action::Canvas => "canvas",
        Action::Browse => "browser_mode",
        Action::Grid => "grid",
        Action::ToggleSidebar => "sidebar",
        Action::ToggleMenu(Menu::Palette) => "palette",
        Action::ToggleMenu(Menu::Settings) => "settings",
        Action::ToggleMenu(Menu::Hosts) => "hosts",
        Action::Voice => "voice",
        Action::Attach => "attach",
        Action::Browser => "browser",
        Action::Editor => "editor",
        Action::FontSize(1) => "font_bigger",
        Action::FontSize(-1) => "font_smaller",
        _ => return None,
    })
}

/// What `velvet do` can run.
const DO_LIST: &str = "velvet do <action>  (any of these; same as its shortcut or button)
  new_terminal  new_workspace  split_right  split_down  close  next  prev  zoom  focus_only  canvas  grid
  sidebar  palette  settings  hosts  voice  attach  browser  browser_mode  editor
  font_bigger  font_smaller  rename  float  add_project  notifications  worktree  refresh_usage  issues";

/// "~/x" → "$HOME/x".
fn shellexpand_home(p: &str) -> String {
    match p.strip_prefix("~") {
        Some(r) => format!("{}{}", std::env::var("HOME").unwrap_or_default(), r),
        None => p.to_string(),
    }
}

fn action_of(id: &str) -> Option<Action> {
    Some(match id {
        "new_terminal" => Action::NewTerminal,
        "new_workspace" => Action::NewWorkspace,
        "split_right" => Action::Split(Dir::Row),
        "split_down" => Action::Split(Dir::Col),
        "close" => Action::Close,
        "next" => Action::Next,
        "prev" => Action::Prev,
        "zoom" => Action::Zoom,
        "focus_only" | "foco" => Action::FocusOnly,
        "canvas" | "board" => Action::Canvas,
        "issues" | "bug" | "debug" => Action::ToggleMenu(Menu::Issues),
        "browser_mode" => Action::Browse,
        "grid" => Action::Grid,
        "sidebar" => Action::ToggleSidebar,
        "palette" => Action::ToggleMenu(Menu::Palette),
        "settings" => Action::ToggleMenu(Menu::Settings),
        "hosts" => Action::ToggleMenu(Menu::Hosts),
        "voice" => Action::Voice,
        "attach" => Action::Attach,
        "browser" => Action::Browser,
        "editor" => Action::Editor,
        "font_bigger" => Action::FontSize(1),
        "font_smaller" => Action::FontSize(-1),
        _ => return None,
    })
}

fn voice_keys() -> String {
    keys::pretty(&keys::combo(keys::index("voice").unwrap_or(0)))
}

struct Item {
    label: SharedString,
    icon: &'static str,
    color: Hsla,
    hint: Option<&'static str>,
    action: Action,
}

enum Kind {
    Term(Entity<TerminalView>),
    Web(WebView),
}

struct Session {
    id: u64,
    ws: u64,
    kind: Kind,
    agent: Option<usize>,
    /// The agent was typed by hand (not launched by Velvet): forget it when it exits.
    seen_agent: bool,
    name: Option<SharedString>,
    was_busy: bool,
    /// When the current burst of output started: short bursts (an `ls`) don't notify.
    busy_since: Option<Instant>,
    attention: bool,
    /// Pictures this pane has seen: pasted, dropped, attached or printed by the program.
    shots: Vec<PathBuf>,
    dismissed: Vec<PathBuf>,
    strip: bool,
    scanned: Instant,
    /// What this terminal is for, written by you (canvas › Papel): the agent opens knowing it.
    role: Option<String>,
    _sub: Option<Subscription>,
}

impl Session {
    fn title(&self, cx: &App) -> SharedString {
        if let Some(n) = &self.name {
            return n.clone();
        }
        match &self.kind {
            Kind::Term(v) => {
                let t = v.read(cx).title.clone();
                // Until the agent names its own tab, the shell's "zsh ~" would hide it.
                match self.agent {
                    Some(a) if t.starts_with("zsh") || t.starts_with("bash") || t.starts_with("fish") || t.is_empty() => AGENTS[a].name.into(),
                    _ => t,
                }
            }
            Kind::Web(w) => {
                let t = w.title();
                if t.is_empty() { "New tab".into() } else { t.into() }
            }
        }
    }

    fn term(&self) -> Option<&Entity<TerminalView>> {
        match &self.kind {
            Kind::Term(v) => Some(v),
            Kind::Web(_) => None,
        }
    }

    fn icon(&self) -> (&'static str, Hsla) {
        match (&self.kind, self.agent) {
            (_, Some(a)) => (AGENTS[a].icon, gpui::rgba(AGENTS[a].color).into()),
            (Kind::Web(_), _) => ("globe", theme::blue()),
            _ => ("terminal", theme::green()),
        }
    }
}

struct Float {
    id: u64,
    b: Bounds<Pixels>,
    minimized: bool,
    /// Minimized out of the grid: its pill puts it back in the layout, not as a float.
    tiled: bool,
}

#[derive(Clone)]
enum CKind {
    Note(String),
    Image(PathBuf),
    /// The video and a still of it.
    Video(PathBuf, PathBuf),
    /// A part of the pipeline: a titled area behind the cards (its hue, 0..360).
    Frame(String, f32),
    /// A channel (#name): its members are cabled to it, posts travel through it.
    Channel(String),
}

struct CItem {
    id: u64,
    b: Bounds<Pixels>,
    kind: CKind,
}

/// Board items never share a number with a pane.
const ITEM_BASE: u64 = 1_000_000;

/// Canvas mode: the workspace becomes an endless board, its terminals real cards on it,
/// lines between them (who answers to whom) and notes, pictures and videos of the work.
#[derive(Default)]
struct Board {
    on: bool,
    /// The grid to go back to.
    saved: Option<Node>,
    /// Where each card was, for the next time.
    spots: Vec<(u64, Bounds<Pixels>)>,
    links: Vec<(u64, u64)>,
    items: Vec<CItem>,
    next: u64,
    pan: Point<Pixels>,
    /// The card whose link button was pressed: the next card clicked gets the line.
    linking: Option<u64>,
    /// Zoom (0 = never set = 1).
    scale: f32,
    /// Free-hand lines drawn on the board, in window coordinates (they move with it).
    strokes: Vec<Ink>,
    /// The pen's color (index in INK_COLORS) and thickness (index in INK_SIZES).
    pen_color: usize,
    pen_size: usize,
    /// Kinds of things not shown right now ("notes", "images", "videos", "parts", "channels", "drawings").
    hidden: Vec<&'static str>,
    /// The pen is on: dragging on the board draws.
    pen: bool,
    /// The right-click menu: where, and on what (a card, an item, or the board itself).
    menu: Option<(Point<Pixels>, Option<u64>)>,
    /// Where the next new agent goes (the right-click spot), while you write its role.
    ask_at: Option<Point<Pixels>>,
    /// Minimized before the canvas (id, was it out of the grid): minimized again after.
    was_min: Vec<(u64, bool)>,
    /// The eraser is on: dragging over a drawn line removes it.
    eraser: bool,
}

impl Board {
    fn k(&self) -> f32 {
        if self.scale <= 0.0 { 1.0 } else { self.scale }
    }

    fn shows(&self, kind: &CKind) -> bool {
        !self.hidden.contains(&ckind_group(kind))
    }
}

/// A line drawn with the pen: its points, color and thickness.
#[derive(Clone)]
struct Ink {
    pts: Vec<Point<Pixels>>,
    color: usize,
    size: usize,
}

/// The pen's colors: ink (black/white with the theme), red, orange, yellow, green, blue, purple.
const INK_COLORS: [(f32, f32, f32); 7] = [(0., 0., -1.), (0., 0.78, 0.58), (28., 0.92, 0.56), (48., 0.95, 0.55), (140., 0.6, 0.45), (212., 0.85, 0.58), (275., 0.65, 0.62)];
const INK_NAMES: [&str; 7] = ["preto", "vermelho", "laranja", "amarelo", "verde", "azul", "roxo"];
const INK_SIZES: [f32; 3] = [1.6, 2.8, 6.0];

fn ink_color(i: usize) -> Hsla {
    let (h, s, l) = INK_COLORS[i.min(INK_COLORS.len() - 1)];
    if l < 0.0 {
        return if theme::paper() { gpui::hsla(0., 0., 0.1, 0.9) } else { gpui::hsla(0., 0., 0.95, 0.9) };
    }
    gpui::hsla(h / 360., s, l, 0.95)
}

/// The group a board item belongs to, for showing/hiding a kind at once.
fn ckind_group(kind: &CKind) -> &'static str {
    match kind {
        CKind::Note(_) => "notes",
        CKind::Image(_) => "images",
        CKind::Video(..) => "videos",
        CKind::Frame(..) => "parts",
        CKind::Channel(_) => "channels",
    }
}

const KIND_GROUPS: [&str; 6] = ["notes", "images", "videos", "parts", "channels", "drawings"];

/// What the user (or Claude) calls a kind: "imagens", "videos", "fotos", "notas", "desenhos"...
fn kind_word(w: &str) -> Option<&'static str> {
    let w = w.to_lowercase();
    let w = w.trim_end_matches('s');
    Some(match w {
        "note" | "nota" | "arquivo" | "file" => "notes",
        "image" | "imagen" | "imagem" | "img" | "foto" | "picture" | "print" | "png" | "jpg" => "images",
        "video" | "vídeo" | "mp4" | "movie" => "videos",
        "part" | "parte" | "frame" | "pipeline" | "stage" => "parts",
        "channel" | "canai" | "canal" | "chan" => "channels",
        "drawing" | "desenho" | "rabisco" | "ink" | "stroke" | "linha" => "drawings",
        _ => return None,
    })
}

struct Ws {
    id: u64,
    path: PathBuf,
    label: Option<SharedString>,
    /// The icon the workspace shows on top instead of its name (picked in its menu).
    icon: Option<String>,
    layout: Option<Node>,
    floats: Vec<Float>,
    zoom: Option<u64>,
    /// Browser mode: (the page that took the window, the layout to go back to, panes it floated).
    browse: Option<(u64, Node, Vec<u64>)>,
    board: Board,
    /// The order of the tabs on top (dragging one sideways changes it). Panes not in it go last.
    tabs: Vec<u64>,
}

impl Ws {
    fn has(&self, id: u64) -> bool {
        self.layout.as_ref().is_some_and(|l| l.contains(id)) || self.floats.iter().any(|f| f.id == id)
    }

    fn order(&self) -> Vec<u64> {
        let mut v = vec![];
        if let Some(l) = &self.layout {
            l.leaves(&mut v);
        }
        v.extend(self.floats.iter().map(|f| f.id));
        if !self.tabs.is_empty() {
            v.sort_by_key(|id| self.tabs.iter().position(|t| t == id).unwrap_or(usize::MAX));
        }
        v
    }
}

struct Saved {
    name: SharedString,
    path: PathBuf,
}

enum Drag {
    Divider { ws: u64, path: Vec<bool>, dir: Dir, area: Bounds<Pixels> },
    /// `docks`: it started in the grid, so dropping it on a pane's half re-tiles it. A card
    /// that was already floating just moves (its dock button puts it back).
    Pane { id: u64, grab: Point<Pixels>, start: Point<Pixels>, moved: bool, docks: bool },
    /// `edges`: -1 the left/top edge moves, 1 the right/bottom one, 0 that axis stays.
    Resize { id: u64, start: Point<Pixels>, from: Bounds<Pixels>, edges: (i8, i8) },
    /// A terminal dragged out of the sidebar, onto a half of a pane.
    Row { id: u64, start: Point<Pixels>, moved: bool },
    /// Canvas: the board itself, a card on it, a card's corner.
    Pan { last: Point<Pixels> },
    /// A frame dragged: the cards and items inside it come along.
    Item { id: u64, grab: Point<Pixels> },
    /// A cable pulled out of a card's port, following the mouse.
    Cable { from: u64, at: Point<Pixels> },
    /// The pen drawing a line.
    Ink,
    /// The eraser rubbing lines out.
    Erase,
    ItemSize { id: u64, start: Point<Pixels>, from: gpui::Size<Pixels> },
    /// A tab on top held by the mouse, Safari style: sideways it slides among the others,
    /// pulled down out of the strip it tears off into a floating pane. `grab`: mouse x - tab x.
    Tab { id: u64, start: Point<Pixels>, grab: Pixels, at: Point<Pixels>, moved: bool },
}

#[derive(Clone, Copy, PartialEq)]
enum EditKind {
    Name,
    Url,
    /// What a terminal is for (canvas).
    Role,
    /// A note's text, a frame's title, a channel's name (canvas items).
    Text,
    /// The role of an agent about to open (canvas › Novo agente).
    NewAgent,
    /// A workspace's name (the address field's Home, two clicks); the id is the workspace's.
    Ws,
}

struct Drop {
    target: Option<u64>,
    dir: Dir,
    after: bool,
    rect: Bounds<Pixels>,
}

/// An empty view the working-dot timer notifies: the workspace redraws (it's an ancestor)
/// while the terminals (cached) and the overlay windows (they observe Velvet) stay put.
pub struct Pulse;

impl Render for Pulse {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub struct Velvet {
    sessions: Vec<Session>,
    workspaces: Vec<Ws>,
    active: u64,
    next_id: u64,
    collapsed: Vec<u64>,
    /// Channels opened in the sidebar (their members and latest posts show under them).
    open_channels: Vec<String>,
    /// The channel open in the Slack-style panel, and its composer.
    chan: String,
    chat_buf: String,
    chat_files: Vec<String>,
    chat_thread: Option<u64>,
    chat_emoji: bool,
    chat_react: Option<u64>,
    /// Editing the channel's name (true) or description (false), and the text so far.
    chat_edit: Option<bool>,
    chat_edit_buf: String,
    /// The "add someone" list is open; the delete button asked "sure?".
    chat_add: bool,
    chat_del: bool,
    /// The channel as a loose window (None = docked beside the sidebar), the drag in
    /// progress (resizing?, mouse on screen at the start, frame at the start), whether the
    /// last press really moved it, and whether typing goes to the chat (false = the terminal).
    chan_rect: Option<Bounds<Pixels>>,
    last_chan_bounds: Option<Bounds<Pixels>>,
    viewport: gpui::Size<Pixels>,
    chan_drag: Option<(bool, (f64, f64), Bounds<Pixels>)>,
    /// The page whose glass pill is showing, since when (fades), and where it was last.
    pill_on: Option<u64>,
    pill_at: Instant,
    pill_last: Option<Bounds<Pixels>>,
    pill_gone: Option<u64>,
    /// Since when the mouse has been away from the shown pill (it lingers a moment).
    pill_away: Option<Instant>,
    pill_grab: bool,
    /// Where each page's pill sits along its top (0 left, 1 right), slid with its ↔ handle.
    pill_x: std::collections::HashMap<u64, f32>,
    pill_slide: bool,
    /// Pages that already had their first look at the pill, and the one showing it now.
    pill_seen: std::collections::HashSet<u64>,
    pill_intro: Option<(u64, Instant)>,
    chan_dragged: bool,
    chat_focus: bool,
    /// The menu-bar mini chat, if open, and when it last closed (a tap on the bubbles that
    /// closed it by stealing focus mustn't reopen it).
    mini: Option<gpui::AnyWindowHandle>,
    mini_on: bool,
    /// The channel popped out into its own window.
    chat_win: Option<gpui::AnyWindowHandle>,
    mini_shut: Instant,
    chat_scroll: gpui::ScrollHandle,
    chat_len: std::cell::Cell<usize>,
    pub(crate) chat_stick: std::cell::Cell<u8>,
    /// The screenshot you just took (macOS saves it to the desktop): offered in the
    /// active terminal's strip until you add it or wave it away.
    fresh_shot: Option<(PathBuf, Instant)>,
    shot_seen: std::time::SystemTime,
    shot_check: Instant,
    /// Changes when an agent makes a group or posts: the sidebar redraws.
    team_sig: u64,
    dl_sig: u64,
    /// The browser pane `velvet web` talks to.
    web_use: Option<u64>,
    /// Scripts/snapshots running in a page: (job id, who waits, give up at).
    web_wait: Vec<(u64, std::sync::mpsc::Sender<Result<String, String>>, Instant)>,
    web_job: u64,
    web_tick: u32,
    saved: Vec<Saved>,
    agents: Vec<usize>,
    hosts: Vec<String>,
    sidebar_open: bool,
    /// Tabs on top with the toolbar hidden: the mouse at the top edge brings it down over the panes.
    top_peek: bool,
    /// The menu a click outside just closed: the same click landing on that menu's button
    /// must not open it again (a second click on a button closes its menu, like the Mac's).
    menu_shut: Option<(Menu, Instant)>,
    /// Going into a sub-page of a menu (1) or back out of it (-1): which way it slides, and a
    /// count that restarts the slide each time.
    menu_dir: f32,
    menu_seq: usize,
    /// A floating pane let go near an edge glides to it: (pane, where it was dropped, when).
    float_glide: Option<(u64, Point<Pixels>, Instant)>,
    /// The toolbar is drawn over the panes (peeking): its pieces get a solid floor.
    top_solid: bool,
    lights_hidden: bool,
    peek_at: Instant,
    /// The tab pressed was already the one you're on: letting go without dragging edits the address.
    tab_press_edit: bool,
    /// The empty terminal ⌘T just opened while you type in the address field: what you type
    /// (claude, google.com) takes its place.
    fresh_tab: Option<u64>,
    /// Mirrors the main window, so the full-screen button can show it's on.
    fullscreen: bool,
    sidebar_from: f32,
    sidebar_at: Instant,
    menu: Menu,
    /// The menu being drawn: the open one, or the one just closed while it fades out.
    menu_view: Menu,
    /// When the open menu closed, and where it was.
    menu_gone: Option<(Instant, Bounds<Pixels>)>,
    menu_last_b: Option<Bounds<Pixels>>,
    menu_at: Instant,
    query: String,
    sel: usize,
    label: String,
    label_editing: bool,
    worktree: bool,
    editing: Option<(u64, String, EditKind)>,
    /// The old name is "selected": the first key replaces it.
    edit_fresh: bool,
    /// Backspace in the address bar hides the autocomplete until you type again.
    ghost_off: bool,
    drag: Option<Drag>,
    drop: Option<Drop>,
    pane_rects: Vec<(u64, Bounds<Pixels>)>,
    content: Bounds<Pixels>,
    usage: Vec<Card>,
    usage_keys: Vec<Source>,
    usage_loading: bool,
    /// Which dock chip the usage card is showing (the one under the mouse).
    usage_chip: Option<usize>,
    /// The account list shown by Menu::Accounts, and whether it opened from the dock.
    accounts: Vec<Account>,
    accounts_low: bool,
    chips: Vec<Chip>,
    usage_at: Option<Instant>,
    copied_at: Option<Instant>,
    voice: Voice,
    preview: Option<PathBuf>,
    config: Config,
    remote: Option<remote::Server>,
    tunnel: Option<remote::Tunnel>,
    /// The tunnel address the QR shows (rebuilt when cloudflared hands a new one).
    tunnel_qr: Option<(usize, Vec<bool>, String)>,
    tunnel_err: Option<String>,
    /// What `velvet who/read/send` inside the panes sees.
    team: crate::team::Registry,
    remote_err: Option<String>,
    /// The pairing link as QR modules (width, dark?), made once per token.
    remote_qr: Option<(usize, Vec<bool>, String)>,
    /// Where the sidebar menu pops (mouse position) and the pane it splits next to.
    menu_anchor: Point<Pixels>,
    /// The + menu opened from the sidebar: it drops from there, not from the top right.
    plus_at: Option<Point<Pixels>>,
    menu_target: Option<u64>,
    /// Files dragged in from Finder: the "throw" shelf drops from the top,
    /// one target per terminal; let go on one and the paths land there.
    throw_at: Option<Instant>,
    throw_hover: Option<Target>,
    /// Where the last throw went, when, and the error if it failed. None in the
    /// middle = still sending (WhatsApp takes a second).
    throw_sent: Option<(Target, Instant, Option<Result<(), String>>)>,
    wa_paired: bool,
    wa_note: Option<(String, bool)>,
    /// What the palette understood from the text typed into it.
    smart: std::cell::RefCell<Vec<Smart>>,
    /// The palette walking you through an action, Spotlight style: what › to whom › what to say.
    flow: Option<Flow>,
    /// WhatsApp chats found for what's typed while picking whom.
    flow_hits: Vec<whatsapp::Chat>,
    /// Linking through the built-in WhatsApp: its QR code, drawn as modules (width, dark).
    wa_qr: Option<(usize, Vec<bool>)>,
    /// Bumped each time Connect starts watching the clipboard, so older watches stop.
    wa_watch: u64,
    /// Typing a name to add a WhatsApp favorite (Settings), and what matched.
    wa_query: Option<String>,
    wa_results: Vec<whatsapp::Chat>,
    /// Active pane before the last sidebar click (that click selects what you clicked).
    prev_active: u64,
    pub(crate) anim: bool,
    /// Only slow things move (agents working: pulsing dots, the dock comet).
    pub(crate) anim_slow: bool,
    slow_tick: bool,
    pulse: Entity<Pulse>,
    /// Canvas: who talked to whom and when (from, to, 0 send / 1 post), for the flying dot.
    talks: Vec<(u64, u64, u8, Instant)>,
    /// Files panes posted, waiting for the canvas to put them under their pane.
    pending_out: Vec<(u64, String)>,
    /// Roles written for agents already running: typed into them on the next tick.
    role_say: Vec<(u64, String)>,
    /// Canvas › Novo agente: the role written, waiting for the agent to open with it.
    pending_agent: Option<String>,
    /// Canvas: the pane that asked for the next new pane (`velvet new` from an agent).
    board_parent: Option<u64>,
    started: Instant,
    /// Tabs on top: where each tab is drawn right now (x from the strip's left, width), sliding
    /// toward its place; when that was last stepped; the width kept after closing one with the
    /// mouse still on the strip (Safari: the next × lands under the mouse); the strip's box.
    tab_anim: std::collections::HashMap<u64, (f32, f32)>,
    tab_frame: Instant,
    /// Panes glide to their new place (split, close, zoom): where each is drawn now, how visible.
    pane_anim: std::collections::HashMap<u64, (Bounds<Pixels>, f32)>,
    pane_frame: Instant,
    /// The workspace and content box last laid out: switching either just snaps.
    pane_key: (Option<u64>, Bounds<Pixels>),
    /// A pane just closed, fading out where it was.
    pane_ghosts: Vec<(Bounds<Pixels>, Instant)>,
    /// Where the drop preview is drawn now and how lit it is: it glides to each new spot.
    drop_anim: std::cell::Cell<Option<(Bounds<Pixels>, f32, Instant)>>,
    tab_freeze: Option<f32>,
    tab_area: Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// The tab the mouse is over (its neighbours drop their hairline).
    tab_hover: Option<u64>,
    signature: Rc<Signature>,
    /// What session.json holds right now, and a tick counter for the autosave.
    /// The shortcut waiting for its new keys (Settings › Keyboard shortcuts).
    rebinding: Option<usize>,
    /// The problem being written in the dock's bug panel.
    issue_buf: String,
    state_saved: String,
    state_tick: u32,
    quitting: bool,
    _quit: Option<Subscription>,
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

/// Overshoots a touch, then settles: menus "pop" instead of just appearing.
fn ease_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c = 1.5;
    1.0 + (c + 1.0) * (t - 1.0).powi(3) + c * (t - 1.0).powi(2)
}

/// What a file dropped on the board shows as: a picture, a video (with a still), or its name.
fn board_kind(p: &Path) -> CKind {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tiff" | "heic" => CKind::Image(p.to_path_buf()),
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi" => CKind::Video(p.to_path_buf(), video_still(p)),
        _ => CKind::Note(format!("📄 {}", p.file_name().and_then(|n| n.to_str()).unwrap_or(""))),
    }
}

/// A frame of the video (1 s in), kept in ~/.cache/velvet/stills.
fn video_still(p: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let dir = home().join(".cache/velvet/stills");
    let _ = std::fs::create_dir_all(&dir);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    std::fs::metadata(p).and_then(|m| m.modified()).ok().hash(&mut h);
    let out = dir.join(format!("{:x}.jpg", h.finish()));
    if !out.exists() {
        let ff = ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].into_iter().find(|f| Path::new(f).exists()).unwrap_or("ffmpeg");
        for at in ["1", "0"] {
            let _ = std::process::Command::new(ff)
                .args(["-y", "-loglevel", "error", "-ss", at, "-i"])
                .arg(p)
                .args(["-frames:v", "1", "-vf", "scale=480:-2"])
                .arg(&out)
                .status();
            if out.exists() {
                break;
            }
        }
    }
    out
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn short(p: &Path) -> SharedString {
    if p == home() { "Home".into() } else { p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into() }
}

/// The path exactly as the disk spells it. macOS stores "Programação" with the accents
/// as separate characters; typed or saved text has them combined. Same folder, different
/// bytes — so every path we keep goes through here before it's compared with another.
fn canon(p: PathBuf) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(&p) {
        return c;
    }
    // Not created yet (a new project): the parent's real spelling + the new name.
    match (p.parent().and_then(|d| std::fs::canonicalize(d).ok()), p.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => p,
    }
}

fn projects_dir() -> PathBuf {
    let h = home();
    ["Programação", "Projects", "Developer", "code"].iter().map(|d| h.join(d)).find(|p| p.is_dir()).unwrap_or(h)
}

/// Recent folders in ~/Programação (or ~/Projects), newest first.
fn saved_projects() -> Vec<Saved> {
    let dir = projects_dir();
    if dir == home() {
        return vec![];
    }
    let mut items: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().take(5).map(|(_, p)| canon(p)).map(|p| Saved { name: short(&p), path: p }).collect()
}

/// `Host` entries from ~/.ssh/config (wildcards left out).
fn ssh_hosts() -> Vec<String> {
    let text = std::fs::read_to_string(home().join(".ssh/config")).unwrap_or_default();
    let mut v = vec![];
    for line in text.lines() {
        let l = line.trim();
        if l.len() > 5 && l[..5].eq_ignore_ascii_case("host ") {
            for h in l[5..].split_whitespace() {
                if !h.contains(['*', '?', '!']) && !v.iter().any(|x| x == h) {
                    v.push(h.to_string());
                }
            }
        }
    }
    v
}

fn git_root(p: &Path) -> Option<PathBuf> {
    let mut cur = Some(p);
    while let Some(c) = cur {
        if c.join(".git").exists() {
            return Some(c.to_path_buf());
        }
        cur = c.parent();
    }
    None
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Paths to pictures that exist, in the order they appear. Handles `\ `-escaped and
/// plain spaces ("Captura de Tela … .png"), quotes, markdown links and file:// URLs.
fn image_paths(text: &str, cwd: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for line in text.lines() {
        let line = line.replace("file://", "");
        let lower = line.to_ascii_lowercase();
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        for ext in crate::terminal::IMAGE_EXTS {
            let pat = format!(".{ext}");
            let mut from = 0;
            while let Some(k) = lower[from..].find(&pat) {
                let end = from + k + pat.len();
                from = end;
                if lower[end..].chars().next().is_some_and(|c| c.is_alphanumeric()) {
                    continue;
                }
                // Every place a path could start before the extension; longest real file wins.
                let mut best: Option<PathBuf> = None;
                for &(i, c) in chars.iter().filter(|(i, _)| *i < end) {
                    let starts = c == '/' || (c == '~' && line[i..].starts_with("~/"));
                    let boundary = i == 0 || line[..i].ends_with([' ', '\t', '"', '\'', '`', '(', '[', '<', '=', ':']);
                    if !starts || !boundary {
                        continue;
                    }
                    let raw = line[i..end].replace("\\ ", " ").replace("\\(", "(").replace("\\)", ")").replace("\\'", "'");
                    let p = match raw.strip_prefix("~/") {
                        Some(rest) => home().join(rest),
                        None => PathBuf::from(&raw),
                    };
                    if p.is_file() {
                        best = Some(p);
                        break;
                    }
                }
                // Relative names with a folder in them ("shots/a.png"), from the shell's folder.
                if best.is_none() {
                    let start = line[..end].rfind([' ', '\t', '"', '\'', '`', '(', '[']).map(|i| i + 1).unwrap_or(0);
                    let tok = &line[start..end];
                    if tok.contains('/') && !tok.starts_with('/') {
                        let p = cwd.join(tok);
                        if p.is_file() {
                            best = Some(p);
                        }
                    }
                }
                if let Some(p) = best {
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl Velvet {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            sessions: vec![],
            workspaces: vec![],
            active: 0,
            next_id: 1,
            collapsed: vec![],
            open_channels: vec![],
            chan: String::new(),
            chat_buf: String::new(),
            chat_files: vec![],
            chat_thread: None,
            chat_emoji: false,
            chat_react: None,
            chat_edit: None,
            chat_edit_buf: String::new(),
            chat_add: false,
            chat_del: false,
            chan_rect: None,
            last_chan_bounds: None,
            viewport: gpui::size(px(1200.), px(800.)),
            chan_drag: None,
            pill_on: None,
            pill_at: Instant::now(),
            pill_last: None,
            pill_gone: None,
            pill_away: None,
            pill_grab: false,
            pill_x: std::collections::HashMap::new(),
            pill_slide: false,
            pill_seen: std::collections::HashSet::new(),
            pill_intro: None,
            chan_dragged: false,
            chat_focus: true,
            mini: None,
            mini_on: false,
            chat_win: None,
            mini_shut: Instant::now(),
            chat_scroll: gpui::ScrollHandle::new(),
            chat_len: std::cell::Cell::new(0),
            chat_stick: std::cell::Cell::new(0),
            fresh_shot: None,
            shot_seen: std::time::SystemTime::now(),
            shot_check: Instant::now(),
            team_sig: 0,
            dl_sig: 0,
            web_use: None,
            web_wait: vec![],
            web_job: 0,
            web_tick: 0,
            saved: saved_projects(),
            agents: (0..AGENTS.len()).filter(|&i| installed(AGENTS[i].cmd) && connected(i)).collect(),
            hosts: ssh_hosts(),
            sidebar_open: true,
            top_peek: false,
            menu_shut: None,
            menu_dir: 0.0,
            menu_seq: 0,
            float_glide: None,
            top_solid: false,
            lights_hidden: false,
            peek_at: Instant::now(),
            tab_press_edit: false,
            fresh_tab: None,
            fullscreen: false,
            sidebar_from: 1.0,
            sidebar_at: Instant::now(),
            menu: Menu::None,
            menu_view: Menu::None,
            menu_gone: None,
            menu_last_b: None,
            menu_at: Instant::now(),
            query: String::new(),
            sel: 0,
            label: String::new(),
            label_editing: false,
            worktree: false,
            editing: None,
            edit_fresh: false,
            ghost_off: false,
            drag: None,
            drop: None,
            pane_rects: vec![],
            content: Bounds::default(),
            usage: vec![],
            usage_keys: vec![],
            usage_loading: false,
            usage_chip: None,
            accounts: vec![],
            accounts_low: false,
            chips: vec![],
            usage_at: None,
            copied_at: None,
            voice: Voice::new(),
            preview: None,
            config: { let c = Config::load(); theme::set_mode(theme::mode_of(&c.backdrop)); c },
            remote: None,
            tunnel: None,
            tunnel_qr: None,
            tunnel_err: None,
            team: Default::default(),
            remote_err: None,
            remote_qr: None,
            menu_anchor: point(px(0.), px(0.)),
            plus_at: None,
            menu_target: None,
            throw_at: None,
            throw_hover: None,
            throw_sent: None,
            wa_paired: whatsapp::paired(),
            wa_note: None,
            smart: std::cell::RefCell::new(vec![]),
            flow: None,
            flow_hits: vec![],
            wa_qr: None,
            wa_watch: 0,
            wa_query: None,
            wa_results: vec![],
            prev_active: 0,
            anim: true,
            anim_slow: false,
            slow_tick: false,
            pulse: cx.new(|_| Pulse),
            talks: vec![],
            pending_out: vec![],
            role_say: vec![],
            pending_agent: None,
            board_parent: None,
            started: Instant::now(),
            tab_anim: Default::default(),
            tab_frame: Instant::now(),
            pane_anim: std::collections::HashMap::new(),
            pane_frame: Instant::now(),
            pane_key: (None, Bounds::default()),
            pane_ghosts: vec![],
            drop_anim: std::cell::Cell::new(None),
            tab_freeze: None,
            tab_area: Rc::new(std::cell::Cell::new(Bounds::default())),
            tab_hover: None,
            signature: Rc::new(Signature::new()),
            rebinding: None,
            issue_buf: String::new(),
            state_saved: String::new(),
            state_tick: 0,
            quitting: false,
            _quit: None,
        };
        this._quit = Some(cx.on_app_quit(|this, cx| {
            this.save_state(cx);
            this.quitting = true;
            this.voice.shutdown();
            async {}
        }));
        if this.config.remote || this.config.tunnel {
            this.set_remote(true);
        }
        if this.config.tunnel {
            this.set_tunnel(true);
        }
        crate::team::install();
        crate::team::start(this.team.clone());
        if std::env::var("VELVET_NO_SPLASH").is_ok() {
            this.started -= Duration::from_secs(10);
        }
        // Test hook: open the settings menu at launch so it can be captured without a keyboard.
        if let Ok(c) = std::env::var("VELVET_TEST_CHANNEL") {
            this.chan = c;
            this.menu = Menu::Channel;
            this.chat_thread = std::env::var("VELVET_TEST_THREAD").ok().and_then(|t| t.parse().ok());
            this.chat_add = std::env::var("VELVET_TEST_INFO").is_ok();
        }
        if let Ok(m) = std::env::var("VELVET_TEST_SETTINGS") {
            this.menu = if m == "sounds" { Menu::Sounds(false) } else { Menu::Settings };
        }
        if std::env::var("VELVET_TEST_ACCOUNTS").is_ok() {
            if let Some(i) = AGENTS.iter().position(|g| g.cmd == "claude") {
                this.accounts = accounts_of(i);
                this.menu = Menu::Accounts(i);
            }
        }
        if !this.restore_state(window, cx) {
            let id = this.spawn_term(home(), std::env::var("VELVET_CMD").ok(), window, cx);
            this.new_workspace(home(), None, id, window, cx);
        }

        // The floating chrome (pills, dock, menus) lives in glass child windows above us.
        let main = window.window_handle();
        let me = cx.entity().downgrade();
        cx.defer(move |cx| crate::overlay::spawn_all(me, main, cx));
        // The chat bubbles in the menu bar.
        if let Some(mut rx) = crate::menubar::install() {
            cx.spawn(async move |this, cx| {
                use futures::StreamExt;
                while rx.next().await.is_some() {
                    if this.update(cx, |this, cx| this.toggle_mini(main, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }

        web::start_blocker();
        crate::history::preload();
        // The page pill: watches where the mouse is (pages swallow its events).
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(40)).await;
            if this.update(cx, |this, cx| this.pill_tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        web::watch_pinch();
        // `velvet web` steps: picked up quickly, run here on the main thread.
        // Quick while pages are being driven, slow when idle (40 wakeups a second kept the Mac from resting).
        cx.spawn_in(window, async move |this, cx| {
            let mut busy_at = Instant::now();
            loop {
                let ms = if busy_at.elapsed() < Duration::from_secs(5) { 25 } else { 120 };
                cx.background_executor().timer(Duration::from_millis(ms)).await;
                match this.update_in(cx, |this, window, cx| {
                    let busy = !this.web_wait.is_empty() || this.team.lock().map(|r| !r.web.is_empty()).unwrap_or(false);
                    this.web_steps(window, cx);
                    // A click inside a page (a native view: Velvet never sees it) makes its pane
                    // the one you're on, so the toolbar lights the right tab.
                    // The trackpad's pinch on the canvas: zoom where the fingers are.
                    web::pinch_wanted(this.board_on());
                    let pinched = if let Some((m, x, y)) = web::take_pinch() {
                        this.board_zoom(point(px(x), px(y)), (1.0 + m).max(0.2), cx);
                        true
                    } else {
                        false
                    };
                    if let Some(v) = web::take_clicked() {
                        let hit = this.sessions.iter().find(|s| matches!(&s.kind, Kind::Web(w) if w.view_id() == v)).map(|s| s.id);
                        if let Some(id) = hit.filter(|&id| id != this.active) {
                            this.select(id, window, cx);
                            cx.notify();
                        }
                    }
                    busy || pinched
                }) {
                    Ok(true) => busy_at = Instant::now(),
                    Ok(false) => {}
                    Err(_) => break,
                }
            }
        })
        .detach();

        // A slow heartbeat: agents that go quiet flip to "done", browser titles update.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            if this.update(cx, |this, cx| {
                this.scan_images(cx);
                this.scan_screenshot(cx);
                // Browser panes off screen for a while give their memory back.
                this.web_tick = this.web_tick.wrapping_add(1);
                if this.web_tick % 5 == 0 {
                    let pressure = web::memory_pressure();
                    for s in &this.sessions {
                        if let Kind::Web(w) = &s.kind {
                            crate::history::saw(s.id, &w.url());
                            w.tick(pressure);
                        }
                    }
                }
                this.sync_remote(cx);
                if this.poll_tunnel() {
                    cx.notify();
                }
                this.sync_team(cx);
                let sig = this.team.lock().map(|r| r.groups.iter().fold(r.groups.len() as u64, |a, g| {
                    a.wrapping_mul(31).wrapping_add(g.log.len() as u64 * 7 + g.members.len() as u64 * 13 + g.seen.iter().map(|s| s.1 as u64).sum::<u64>() + g.log.iter().map(|m| m.reactions.iter().map(|r| r.1.len() as u64 * 3 + 1).sum::<u64>()).sum::<u64>())
                })).unwrap_or(0);
                // An open channel is being read: its new posts count as seen.
                if this.menu == Menu::Channel || this.mini_on || this.chat_win.is_some() {
                    let n = this.chan.clone();
                    this.mark_channel_read(&n);
                }
                let unread = this.team.lock().map(|r| r.groups.iter().map(|g| g.log.len().saturating_sub(g.seen.iter().find(|s| s.0 == 0).map(|s| s.1).unwrap_or(0))).sum::<usize>()).unwrap_or(0);
                crate::menubar::set_badge(unread);
                if sig != this.team_sig {
                    this.team_sig = sig;
                    cx.notify();
                }
                // Downloads: the toolbar's ring and list follow along.
                let dl = web::downloads_gen();
                if dl != this.dl_sig {
                    this.dl_sig = dl;
                    cx.notify();
                }
                crate::glass::resync();
                // Backdrop sampling (pills recolouring over light content) is off: reading the
                // screen behind the window was the suspect for the grey flashes.
                this.state_tick += 1;
                // Not in the first seconds: resumed agents are still booting behind their shells.
                if this.state_tick % 5 == 0 && remote::take_outbox() > 0 {
                    cx.notify();
                }
                if this.state_tick % 5 == 0 {
                    this.save_state(cx);
                }
                // An agent typed by hand gets its icon too, and loses it when it quits.
                for i in 0..this.sessions.len() {
                    let s = &this.sessions[i];
                    if s.agent.is_some() && !s.seen_agent {
                        continue;
                    }
                    let Some(v) = s.term() else { continue };
                    let found = v.read(cx).foreground().and_then(|(a, e)| source_of(&a, &e)).map(|src| src.agent);
                    if found != s.agent {
                        this.sessions[i].agent = found;
                        this.sessions[i].seen_agent = found.is_some();
                        cx.notify();
                    }
                }
                let chips = this.dock_chips(cx);
                if chips != this.chips {
                    this.chips = chips;
                    if this.usage_chip.is_some_and(|i| i >= this.chips.len()) {
                        this.usage_chip = None;
                    }
                    cx.notify();
                }
                // Each chip's percent stays fresh on its own: new accounts at once, the rest every minute.
                let stale = this.usage_at.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
                if !this.usage_loading && (stale || this.usage_sources() != this.usage_keys) && !this.chips.is_empty() {
                    this.refresh_usage(cx);
                }
                if this.sessions.iter().any(|s| s.agent.is_some() || s.was_busy || matches!(s.kind, Kind::Web(_))) || this.voice.error.is_some() {
                    cx.notify()
                }
            }).is_err() {
                break;
            }
        })
        .detach();
        this
    }

    // ---------- remembering the session across restarts ----------

    /// Everything needed to reopen as it is now: workspaces, splits, folders, and
    /// for a pane with an agent in front, the command that resumes its conversation.
    fn snapshot(&self, cx: &App) -> String {
        let mut active = serde_json::Value::Null;
        let mut wss = vec![];
        let mut spots: Vec<(u64, usize, usize)> = vec![];
        for (wi, w) in self.workspaces.iter().enumerate() {
            let mut ids = w.order();
            // Browser mode's hidden tabs are panes too.
            if w.browse.is_some() {
                for t in self.browse_tabs(wi) {
                    if !ids.contains(&t) {
                        ids.push(t);
                    }
                }
            }
            // Browser mode is saved as the layout it goes back to.
            let back = if w.browse.is_some() {
                self.browse_back(wi)
            } else if w.board.on {
                // Canvas mode is saved as the grid it goes back to.
                w.board.saved.clone()
            } else {
                None
            };
            let panes: Vec<serde_json::Value> = ids
                .iter()
                .enumerate()
                .map(|(pi, &id)| {
                    let Some(s) = self.session(id) else { return serde_json::json!({}) };
                    spots.push((id, wi, pi));
                    if id == self.active {
                        active = serde_json::json!([wi, pi]);
                    }
                    let mut p = match &s.kind {
                        Kind::Web(wv) => serde_json::json!({ "url": wv.url() }),
                        Kind::Term(v) => {
                            let v = v.read(cx);
                            let mut cwd = v.live_cwd();
                            let (mut agent, mut cmd) = (None, None);
                            if let Some((pid, args, env)) = v.foreground_proc() {
                                if let Some(src) = source_of(&args, &env) {
                                    let (c, dir) = restore::resume_cmd(AGENTS[src.agent].cmd, pid, &args, &env);
                                    cwd = dir.unwrap_or(cwd);
                                    agent = Some(src.agent);
                                    cmd = Some(c);
                                }
                            }
                            serde_json::json!({ "cwd": cwd.to_string_lossy(), "agent": agent, "cmd": cmd })
                        }
                    };
                    p["name"] = serde_json::json!(s.name.as_ref().map(|n| n.to_string()));
                    if let Some(f) = w.floats.iter().find(|f| f.id == id).filter(|f| !back.as_ref().is_some_and(|b| b.contains(f.id))) {
                        p["float"] = serde_json::json!([f32::from(f.b.origin.x), f32::from(f.b.origin.y), f32::from(f.b.size.width), f32::from(f.b.size.height)]);
                        p["minimized"] = serde_json::json!(f.minimized);
                        p["tiled"] = serde_json::json!(f.tiled);
                    }
                    p
                })
                .collect();
            wss.push(serde_json::json!({
                "path": w.path.to_string_lossy(),
                "label": w.label.as_ref().map(|l| l.to_string()),
                "icon": w.icon.clone(),
                "layout": back.as_ref().or(w.layout.as_ref()).map(|l| restore::node_to_json(l, &ids)),
                "panes": panes,
            }));
        }
        // Groups and their channels, with members by place (workspace, pane): ids are new each run.
        let spot = |id: u64| spots.iter().find(|s| s.0 == id).map(|s| serde_json::json!([s.1, s.2]));
        let groups: Vec<serde_json::Value> = self.team.lock().map(|r| {
            r.groups.iter().map(|g| serde_json::json!({
                "name": g.name,
                "topic": g.topic,
                "members": g.members.iter().filter_map(|id| spot(*id)).collect::<Vec<_>>(),
                "next_id": g.next_id,
                "log": g.log.iter().map(|m| serde_json::json!({
                    "id": m.id, "from": m.from, "text": m.text, "at": m.at, "parent": m.parent, "files": m.files,
                    "reactions": m.reactions.iter().map(|(e, w)| serde_json::json!([e, w])).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "seen": g.seen.iter().filter_map(|(id, n)| if *id == 0 { Some(serde_json::json!(["you", n])) } else { spot(*id).map(|p| serde_json::json!([p, n])) }).collect::<Vec<_>>(),
            })).collect()
        }).unwrap_or_default();
        serde_json::json!({ "version": 1, "active": active, "workspaces": wss, "groups": groups }).to_string()
    }

    fn save_state(&mut self, cx: &App) {
        if self.quitting || self.sessions.is_empty() || self.state_tick < 25 {
            return;
        }
        let body = self.snapshot(cx);
        if body != self.state_saved {
            restore::save(&body);
            self.state_saved = body;
        }
    }

    /// Reopens what the last run left. False when there's nothing to bring back.
    fn restore_state(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(state) = restore::load() else { return false };
        let want = (state["active"][0].as_u64(), state["active"][1].as_u64());
        let mut focus = None;
        let mut spots: Vec<(u64, u64, u64)> = vec![];
        for (wi, w) in state["workspaces"].as_array().into_iter().flatten().enumerate() {
            let path = Some(PathBuf::from(w["path"].as_str().unwrap_or_default())).filter(|p| p.is_dir()).unwrap_or_else(home);
            let ws = self.fresh_id();
            let (mut ids, mut floats) = (vec![], vec![]);
            for (pi, p) in w["panes"].as_array().into_iter().flatten().enumerate() {
                let id = if let Some(url) = p["url"].as_str() {
                    let Some(wv) = WebView::new(window, url) else {
                        ids.push(0);
                        continue;
                    };
                    let id = self.fresh_id();
                    self.sessions.push(Session { id, ws: 0, kind: Kind::Web(wv), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: None });
                    id
                } else {
                    let cwd = p["cwd"].as_str().map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(|| path.clone());
                    let agent = p["agent"].as_u64().map(|a| a as usize).filter(|a| *a < AGENTS.len());
                    // An agent that isn't installed anymore comes back as a plain shell.
                    let cmd = p["cmd"].as_str().filter(|_| agent.is_none_or(|a| installed(AGENTS[a].cmd))).map(str::to_string);
                    let resumed = cmd.is_some();
                    let id = self.spawn_term(cwd, cmd, window, cx);
                    if let (Some(a), true, Some(i)) = (agent, resumed, self.idx(id)) {
                        self.sessions[i].agent = Some(a);
                        if let Some(v) = self.sessions[i].term() {
                            v.update(cx, |v, _| v.title = AGENTS[a].name.into());
                        }
                    }
                    id
                };
                if let Some(i) = self.idx(id) {
                    self.sessions[i].ws = ws;
                    self.sessions[i].name = p["name"].as_str().map(|n| n.to_string().into());
                }
                if let Some(f) = p["float"].as_array().filter(|f| f.len() == 4) {
                    let n = |i: usize| px(f[i].as_f64().unwrap_or(0.) as f32);
                    floats.push(Float { id, b: Bounds::new(point(n(0), n(1)), gpui::size(n(2).max(px(160.)), n(3).max(px(120.)))), minimized: p["minimized"] == true, tiled: p["tiled"] == true });
                }
                if want == (Some(wi as u64), Some(pi as u64)) {
                    focus = Some(id);
                }
                if id != 0 {
                    spots.push((id, wi as u64, pi as u64));
                }
                ids.push(id);
            }
            let mut layout = restore::node_from_json(&w["layout"], &ids);
            // Nobody gets lost: a pane the tree doesn't know lands beside the last one.
            for &id in ids.iter().filter(|id| **id != 0) {
                if layout.as_ref().is_some_and(|l| l.contains(id)) || floats.iter().any(|f| f.id == id) {
                    continue;
                }
                match &mut layout {
                    Some(l) => {
                        let mut v = vec![];
                        l.leaves(&mut v);
                        l.split(*v.last().unwrap(), id, Dir::Row, true);
                    }
                    None => layout = Some(Node::Leaf(id)),
                }
            }
            if layout.is_none() && floats.is_empty() {
                continue;
            }
            self.workspaces.push(Ws { id: ws, path: canon(path), label: w["label"].as_str().map(|l| l.to_string().into()), icon: w["icon"].as_str().filter(|i| WS_ICONS.contains(i)).map(str::to_string), layout, floats, zoom: None, browse: None, board: Board::default(), tabs: vec![] });
        }
        // Groups and channels come back with their posts, on the panes that came back.
        let at = |v: &serde_json::Value| spots.iter().find(|s| Some(s.1) == v[0].as_u64() && Some(s.2) == v[1].as_u64()).map(|s| s.0);
        let groups: Vec<crate::team::Group> = state["groups"].as_array().into_iter().flatten().filter_map(|g| {
            let name = g["name"].as_str()?.to_string();
            let members: Vec<u64> = g["members"].as_array().into_iter().flatten().filter_map(at).collect();
            let log: Vec<crate::team::Msg> = g["log"].as_array().into_iter().flatten().enumerate().filter_map(|(i, e)| {
                // Older saves kept [from, text, at].
                if e.is_array() {
                    return Some(crate::team::Msg { id: i as u64 + 1, from: e[0].as_str()?.to_string(), text: e[1].as_str()?.to_string(), at: e[2].as_u64().unwrap_or(0), ..Default::default() });
                }
                Some(crate::team::Msg {
                    id: e["id"].as_u64()?,
                    from: e["from"].as_str()?.to_string(),
                    text: e["text"].as_str().unwrap_or("").to_string(),
                    at: e["at"].as_u64().unwrap_or(0),
                    parent: e["parent"].as_u64(),
                    files: e["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)).collect(),
                    reactions: e["reactions"].as_array().into_iter().flatten().filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_array()?.iter().filter_map(|w| w.as_str().map(str::to_string)).collect()))).collect(),
                })
            }).collect();
            let next_id = g["next_id"].as_u64().unwrap_or(0).max(log.iter().map(|m| m.id).max().unwrap_or(0));
            let seen = g["seen"].as_array().into_iter().flatten().filter_map(|e| Some((if e[0] == "you" { 0 } else { at(&e[0])? }, e[1].as_u64()? as usize))).collect();
            let topic = g["topic"].as_str().unwrap_or("").to_string();
            Some(crate::team::Group { name, topic, members, log, seen, next_id })
        }).collect();
        if let Ok(mut r) = self.team.lock() {
            r.groups = groups;
        }
        let Some(first) = self.sessions.first().map(|s| s.id) else { return false };
        self.select(focus.unwrap_or(first), window, cx);
        true
    }

    // ---------- sessions and workspaces ----------

    fn idx(&self, id: u64) -> Option<usize> {
        self.sessions.iter().position(|s| s.id == id)
    }

    fn session(&self, id: u64) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    fn ws_idx(&self, ws: u64) -> Option<usize> {
        self.workspaces.iter().position(|w| w.id == ws)
    }

    fn cur_ws(&self) -> Option<usize> {
        self.session(self.active).and_then(|s| self.ws_idx(s.ws))
    }

    fn fresh_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Starts a terminal (not yet placed anywhere).
    fn spawn_term(&mut self, cwd: PathBuf, cmd: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        let id = self.fresh_id();
        let font = self.config.font_size;
        let view = cx.new(|cx| {
            let mut v = TerminalView::with_command(cwd, cmd.as_deref(), cx);
            v.set_font_size(font);
            v
        });
        let sub = cx.subscribe_in(&view, window, move |this, _, event, window, cx| match event {
            TerminalEvent::TitleChanged => cx.notify(),
            TerminalEvent::Exited => this.close(id, window, cx),
            TerminalEvent::Attached(paths) => this.add_shots(id, paths.clone(), cx),
            TerminalEvent::Bell => {
                let looking = this.active == id && window.is_window_active();
                if !looking {
                    if let Some(i) = this.idx(id) {
                        this.sessions[i].attention = true;
                    }
                    alert::ring(&this.config.sound_ask, this.config.notify);
                    cx.notify();
                }
            }
        });
        self.sessions.push(Session { id, ws: 0, kind: Kind::Term(view), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: Some(sub) });
        id
    }

    fn new_workspace(&mut self, path: PathBuf, label: Option<SharedString>, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.fresh_id();
        self.workspaces.push(Ws { id: ws, path: canon(path), label, icon: None, layout: Some(Node::Leaf(id)), floats: vec![], zoom: None, browse: None, board: Board::default(), tabs: vec![] });
        if let Some(i) = self.idx(id) {
            self.sessions[i].ws = ws;
        }
        self.select(id, window, cx);
    }

    /// The split direction that keeps panes closest to square.
    fn auto_dir(&self, target: u64) -> Dir {
        match self.pane_rects.iter().find(|p| p.0 == target) {
            Some((_, b)) if b.size.height > b.size.width * 0.62 => Dir::Col,
            Some(_) => Dir::Row,
            None => Dir::Row,
        }
    }

    /// Puts a new pane next to the active one, in the current workspace.
    fn place(&mut self, id: u64, dir: Option<Dir>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else {
            return self.new_workspace(home(), None, id, window, cx);
        };
        // Canvas: a new pane is one more card, beside the one you're on.
        if self.workspaces[wi].board.on {
            let ws = self.workspaces[wi].id;
            if let Some(i) = self.idx(id) {
                self.sessions[i].ws = ws;
            }
            let b = self.board_spot(wi, id);
            self.workspaces[wi].floats.push(Float { id, b, minimized: false, tiled: false });
            let k = self.workspaces[wi].board.k();
            if let Some(v) = self.session(id).and_then(|s| s.term()) {
                v.update(cx, |v, _| v.set_scale(k));
            }
            return self.select(id, window, cx);
        }
        // Browser mode: a page becomes a new tab, a terminal the floating card.
        if self.workspaces[wi].browse.is_some() {
            let ws = self.workspaces[wi].id;
            if let Some(i) = self.idx(id) {
                self.sessions[i].ws = ws;
            }
            if self.session(id).is_some_and(|s| matches!(s.kind, Kind::Web(_))) {
                return self.browse_tab(id, window, cx);
            }
            let b = self.browse_card();
            let w = &mut self.workspaces[wi];
            for f in w.floats.iter_mut() {
                f.minimized = true;
            }
            w.floats.push(Float { id, b, minimized: false, tiled: false });
            return self.select(id, window, cx);
        }
        let target = if self.workspaces[wi].layout.as_ref().is_some_and(|l| l.contains(self.active)) {
            Some(self.active)
        } else {
            self.workspaces[wi].layout.as_ref().map(|l| {
                let mut v = vec![];
                l.leaves(&mut v);
                *v.last().unwrap()
            })
        };
        let dir = dir.unwrap_or_else(|| target.map(|t| self.auto_dir(t)).unwrap_or(Dir::Row));
        let w = &mut self.workspaces[wi];
        w.zoom = None;
        match (&mut w.layout, target) {
            (Some(l), Some(t)) => {
                l.split(t, id, dir, true);
            }
            _ => w.layout = Some(Node::Leaf(id)),
        }
        let ws = w.id;
        if let Some(i) = self.idx(id) {
            self.sessions[i].ws = ws;
        }
        self.select(id, window, cx);
    }

    fn cwd_of(&self, id: u64, cx: &App) -> PathBuf {
        match self.session(id) {
            Some(Session { kind: Kind::Term(v), .. }) => v.read(cx).live_cwd(),
            Some(s) => self.ws_idx(s.ws).map(|w| self.workspaces[w].path.clone()).unwrap_or_else(home),
            None => home(),
        }
    }

    fn active_cwd(&self, cx: &App) -> PathBuf {
        self.cwd_of(self.active, cx)
    }

    fn take_label(&mut self) -> Option<SharedString> {
        let l = std::mem::take(&mut self.label);
        self.label_editing = false;
        if l.trim().is_empty() { None } else { Some(l.trim().to_string().into()) }
    }

    /// `account` = the login folder to use (None = the CLI's default one).
    fn launch_agent(&mut self, a: usize, account: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.launch_agent_with(a, account, None, window, cx);
    }

    /// Starts agent #a (optionally with a first message); the new pane's id.
    fn launch_agent_with(&mut self, a: usize, account: Option<PathBuf>, prompt: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        let cwd = self.active_cwd(cx);
        let label = self.take_label();
        if !installed(AGENTS[a].cmd) {
            // Not installed yet: open a pane with the official installer typed in, ready for Enter.
            let id = self.spawn_term(cwd, None, window, cx);
            self.set_name(id, Some(format!("Set up {}", AGENTS[a].name).into()));
            self.type_later(id, AGENTS[a].setup.to_string(), cx);
            self.place(id, None, window, cx);
            return None;
        }
        let mut cmd = AGENTS[a].cmd.to_string();
        if let Some(p) = &prompt {
            cmd = format!("{cmd} {}", sh_quote(p));
        }
        let default = |d: &PathBuf| *d == home().join(".claude") || *d == home().join(".codex");
        let var = if AGENTS[a].cmd == "codex" { "CODEX_HOME" } else { "CLAUDE_CONFIG_DIR" };
        match account {
            Some(d) if !default(&d) => cmd = format!("{var}={} {cmd}", sh_quote(&d.to_string_lossy())),
            // The default login, even if Velvet itself was started with another one set.
            Some(_) if has_accounts(a) && std::env::var(var).is_ok() => cmd = format!("(unset {var}; {cmd})"),
            _ => {}
        }
        if self.worktree {
            if let Some(root) = git_root(&cwd) {
                let repo = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "repo".into());
                let name = label.as_ref().map(|l| slug(l)).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{}-{}", AGENTS[a].cmd, self.next_id));
                let dir = root.parent().unwrap_or(&root).join(format!("{repo}-{name}"));
                let d = sh_quote(&dir.to_string_lossy());
                cmd = format!("git -C {} worktree add -q -b velvet/{name} {d} && cd {d} && {cmd}", sh_quote(&root.to_string_lossy()));
            }
        }
        let id = self.spawn_term(cwd, Some(cmd), window, cx);
        if let Some(i) = self.idx(id) {
            self.sessions[i].agent = Some(a);
            if let Some(v) = self.sessions[i].term() {
                v.update(cx, |v, _| v.title = AGENTS[a].name.into());
            }
        }
        self.set_name(id, label);
        self.place(id, None, window, cx);
        Some(id)
    }

    // ---------- pictures ----------

    fn add_shots(&mut self, id: u64, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(i) = self.idx(id) else { return };
        let s = &mut self.sessions[i];
        for p in paths.into_iter().filter(|p| is_image(p)) {
            s.dismissed.retain(|d| *d != p);
            s.shots.retain(|x| *x != p);
            s.shots.push(p);
            s.strip = true;
        }
        let n = s.shots.len();
        if n > 24 {
            s.shots.drain(..n - 24);
        }
        cx.notify();
    }

    /// Files dropped or picked: their paths go into the prompt, pictures show up below it.
    fn attach(&mut self, id: u64, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let Some(v) = self.session(id).and_then(|s| s.term()).cloned() else { return };
        v.read(cx).insert_paths(&paths);
        self.add_shots(id, paths, cx);
        self.select(id, window, cx);
    }

    /// Thrown at a terminal: the paths are typed there, you stay where you are.
    fn throw_to(&mut self, t: Target, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.throw_hover = None;
        match t {
            Target::Term(id) => {
                let Some(v) = self.session(id).and_then(|s| s.term()).cloned() else { return };
                v.read(cx).insert_paths(&paths);
                self.add_shots(id, paths, cx);
                self.throw_sent = Some((t, Instant::now(), Some(Ok(()))));
            }
            Target::Phone => {
                let n = remote::offer(&paths);
                self.throw_sent = Some((t, Instant::now(), Some(if n > 0 { Ok(()) } else { Err("Nothing to send".into()) })));
                if n > 0 {
                    alert::ring(&self.config.sound_done, false);
                }
            }
            Target::Chat(i) => {
                let Some((chat, _)) = self.config.favorites.get(i).cloned() else { return };
                self.throw_sent = Some((t, Instant::now(), None));
                let task = cx.background_executor().spawn(async move { whatsapp::send_files(&chat, &paths) });
                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if res.is_ok() {
                            alert::ring(&this.config.sound_done, false);
                        }
                        this.throw_sent = Some((t, Instant::now(), Some(res)));
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn wa_search(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.wa_query.clone() else { return };
        // Waits for a pause in the typing: one search per word, not one per letter.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            if this.update(cx, |this, _| this.query.trim() != q).unwrap_or(true) {
                return;
            }
            let res = cx.background_executor().spawn({
                let q = q.clone();
                async move { whatsapp::find_chats(&q) }
            }).await;
            let _ = this.update(cx, |this, cx| {
                // A newer keystroke already asked again: drop this answer.
                if this.wa_query.as_deref() != Some(q.as_str()) {
                    return;
                }
                match res {
                    Ok(v) => {
                        this.wa_results = v;
                        this.wa_note = None;
                    }
                    Err(e) => this.wa_note = Some((e, true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_throw(&self, content: Bounds<Pixels>, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        const TILE: f32 = 64.0;
        let sent = self.throw_sent.clone().filter(|s| s.2.is_none() || s.1.elapsed() < Duration::from_millis(if matches!(s.2, Some(Err(_))) { 3200 } else { 1700 }));
        let (t, out) = match (self.throw_at, &sent) {
            (_, Some((_, at, Some(r)))) => (1.0, (at.elapsed().as_secs_f32() - if r.is_err() { 2.7 } else { 1.2 }).max(0.0) / 0.5),
            (_, Some((_, _, None))) => (1.0, 0.0),
            (Some(at), None) => ((at.elapsed().as_secs_f32() * 1000.0 / 260.0).min(1.0), 0.0),
            _ => return None,
        };
        let terms: Vec<(Target, SharedString, &'static str, Hsla)> = self
            .ordered()
            .into_iter()
            .filter_map(|id| {
                let s = self.session(id)?;
                s.term()?;
                let (ic, col) = s.icon();
                Some((Target::Term(id), s.title(cx), ic, col))
            })
            .take(7)
            .collect();
        let mut chats: Vec<(Target, SharedString)> = if self.wa_paired {
            self.config.favorites.iter().enumerate().take(7).map(|(i, f)| (Target::Chat(i), SharedString::from(f.1.clone()))).collect()
        } else {
            vec![]
        };
        // Remote control on: your phone is a place to throw things too.
        if self.remote.is_some() {
            chats.insert(0, (Target::Phone, SharedString::from("iPhone")));
        }
        if terms.is_empty() && chats.is_empty() {
            return None;
        }
        let n = terms.len() + chats.len();
        let w = (40.0 + n as f32 * (TILE + 8.0) - 8.0 + if !chats.is_empty() && !terms.is_empty() { 17.0 } else { 0.0 }).max(320.0);
        let pop = ease_back(t);
        let alpha = ease_out(t) * (1.0 - out.clamp(0.0, 1.0));
        let x = content.origin.x + (content.size.width - px(w)) / 2.0;
        let y = px(TITLEBAR_H + 6.0 - 14.0 * (1.0 - pop));

        let name = |t: Target| -> SharedString {
            terms.iter().find(|x| x.0 == t).map(|x| x.1.clone()).or_else(|| chats.iter().find(|x| x.0 == t).map(|x| x.1.clone())).unwrap_or_default()
        };
        let line = |txt: String, weight: FontWeight, color: Hsla| div().text_size(px(13.)).font_weight(weight).text_color(color).child(SharedString::from(txt));
        let head: gpui::AnyElement = match (&sent, self.throw_hover) {
            (Some((t, _, Some(Ok(())))), _) => div().flex().items_center().gap(px(7.))
                .child(div().size(px(16.)).rounded_full().bg(theme::green()).flex().items_center().justify_center().child(icon("check", ICON_SM, gpui::black())))
                .child(line(format!("Sent to {}", name(*t)), FontWeight::SEMIBOLD, theme::text()))
                .into_any_element(),
            (Some((_, _, Some(Err(e)))), _) => div().flex().items_center().gap(px(7.))
                .child(div().size(px(16.)).rounded_full().bg(theme::rec()).flex().items_center().justify_center().child(icon("x", ICON_SM, gpui::white())))
                .child(line(e.clone(), FontWeight::MEDIUM, theme::text_soft()))
                .into_any_element(),
            (Some((t, at, None)), _) => {
                let dots = ".".repeat(1 + (at.elapsed().as_millis() / 350 % 3) as usize);
                line(format!("Sending to {}{dots}", name(*t)), FontWeight::SEMIBOLD, theme::text()).into_any_element()
            }
            (None, Some(t)) => line(format!("Send to {}", name(t)), FontWeight::SEMIBOLD, theme::text()).into_any_element(),
            _ => line("Throw it at someone".into(), FontWeight::MEDIUM, theme::text_dim()).into_any_element(),
        };

        let hover_drop = |el: gpui::Stateful<gpui::Div>, t: Target, cx: &mut Context<Self>| {
            el.on_drag_move::<ExternalPaths>(cx.listener(move |this, e: &gpui::DragMoveEvent<ExternalPaths>, _, cx| {
                let inside = e.bounds.contains(&e.event.position);
                if inside && this.throw_hover != Some(t) {
                    this.throw_hover = Some(t);
                    cx.notify();
                } else if !inside && this.throw_hover == Some(t) {
                    this.throw_hover = None;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                this.throw_to(t, paths.paths().to_vec(), cx);
                cx.stop_propagation();
            }))
        };
        let is_hot = |t: Target| self.throw_hover == Some(t) || sent.as_ref().is_some_and(|s| s.0 == t);

        let mut row = div().flex().items_center().gap(px(8.)).justify_center();
        for (i, (tg, title, ic, col)) in terms.iter().cloned().enumerate() {
            let hot = is_hot(tg);
            let tile = div()
                .id(("throw", i))
                .w(px(TILE))
                .h(px(TILE))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .rounded(px(14.))
                .border_1()
                .border_color(if hot { theme::drop_border() } else { gpui::hsla(0., 0., 1., 0.06) })
                .bg(if hot { theme::drop_fill() } else { gpui::hsla(0., 0., 1., 0.04) })
                .child(icon(ic, ICON_LG, if hot { theme::text() } else { col }))
                .child(
                    div().max_w(px(TILE - 8.)).text_size(px(10.)).text_color(if hot { theme::text() } else { theme::text_dim() })
                        .whitespace_nowrap().overflow_hidden().text_ellipsis().child(title),
                );
            row = row.child(hover_drop(tile, tg, cx));
        }
        if !chats.is_empty() && !terms.is_empty() {
            row = row.child(div().w(px(1.)).h(px(40.)).mx(px(4.)).bg(theme::hairline()));
        }
        for (i, (tg, title)) in chats.iter().cloned().enumerate() {
            let hot = is_hot(tg);
            let tile = div()
                .id(("throw-wa", i))
                .w(px(TILE))
                .h(px(TILE))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .rounded(px(14.))
                .when(hot, |d| d.bg(if tg == Target::Phone { gpui::hsla(0.6, 0.6, 0.6, 0.18) } else { gpui::rgba(0x25d36626).into() }))
                .child(if tg == Target::Phone {
                    div().size(px(if hot { 36. } else { 32. })).rounded_full().flex().items_center().justify_center().bg(gpui::hsla(0., 0., 1., 0.10)).child(icon("phone", ICON, theme::text())).into_any_element()
                } else {
                    avatar(&title, if hot { 36. } else { 32. }, hot).into_any_element()
                })
                .child(
                    div().max_w(px(TILE - 6.)).text_size(px(10.)).text_color(if hot { theme::text() } else { theme::text_dim() })
                        .whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(first_name(&title))),
                );
            row = row.child(hover_drop(tile, tg, cx));
        }

        // Fine dot grid (the shelf's texture) and, once sent, a soft glow from the top.
        let glow = match &sent {
            Some((_, at, Some(Ok(())))) => Some((at.elapsed().as_secs_f32(), 0.45)),
            Some((_, at, Some(Err(_)))) => Some((at.elapsed().as_secs_f32(), 0.0)),
            _ => None,
        };
        let texture = canvas(|_, _, _| {}, move |b, _, window, _| {
            let step = 9.0;
            let (cols, rows) = ((f32::from(b.size.width) / step) as i32, (f32::from(b.size.height) / step) as i32);
            for r in 1..rows {
                for c in 1..cols {
                    let p = point(b.origin.x + px(c as f32 * step), b.origin.y + px(r as f32 * step));
                    window.paint_quad(gpui::fill(Bounds::new(p, gpui::size(px(1.), px(1.))), gpui::hsla(0., 0., 1., 0.07)));
                }
            }
            if let Some((e, hue)) = glow {
                let k = (1.0 - (e / 1.4)).clamp(0.0, 1.0);
                let c = point(b.origin.x + b.size.width / 2.0, b.origin.y - px(10.));
                for i in 0..14 {
                    let r = 16.0 + i as f32 * 9.0;
                    let a = 0.045 * k * (1.0 - i as f32 / 14.0);
                    let bb = Bounds::new(point(c.x - px(r * 1.6), c.y - px(r)), gpui::size(px(r * 3.2), px(r * 2.0)));
                    window.paint_quad(gpui::fill(bb, gpui::hsla(hue, 0.8, 0.6, a)).corner_radii(px(r)));
                }
            }
        })
        .absolute()
        .size_full();

        Some(
            div()
                .id("throw-shelf")
                .absolute()
                .left(x)
                .top(y)
                .w(px(w))
                .occlude()
                .opacity(alpha)
                .rounded(px(22.))
                .bg(gpui::rgba(0x1b1c20f2))
                .border_1()
                .border_color(theme::glass_border())
                .shadow_lg()
                .overflow_hidden()
                .child(texture)
                .child(
                    div().relative().flex().flex_col().items_center().gap(px(12.)).pt(px(14.)).pb(px(14.)).px(px(20.))
                        .child(head)
                        .child(row),
                )
                .into_any_element(),
        )
    }

    fn pick_files(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Enviar".into()) });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = win.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.attach(id, paths, window, cx));
                });
            }
        })
        .detach();
    }

    /// Pictures a program mentions (absolute or ~/ paths that exist) show up in its strip.
    fn scan_images(&mut self, cx: &mut Context<Self>) {
        let mut found: Vec<(u64, Vec<PathBuf>)> = vec![];
        for s in self.sessions.iter_mut() {
            let Kind::Term(v) = &s.kind else { continue };
            let v = v.read(cx);
            if v.last_output <= s.scanned {
                continue;
            }
            s.scanned = Instant::now();
            let text = v.recent_text(400);
            let new: Vec<PathBuf> = image_paths(&text, &v.cwd).into_iter().filter(|p| !s.shots.contains(p) && !s.dismissed.contains(p)).collect();
            if !new.is_empty() {
                found.push((s.id, new));
            }
        }
        for (id, paths) in found {
            self.add_shots(id, paths, cx);
        }
    }

    /// A new screenshot on the desktop (or wherever macOS is set to save them).
    fn scan_screenshot(&mut self, cx: &mut Context<Self>) {
        if self.fresh_shot.as_ref().is_some_and(|f| f.1.elapsed() > Duration::from_secs(300)) {
            self.fresh_shot = None;
            cx.notify();
        }
        if self.shot_check.elapsed() < Duration::from_millis(900) {
            return;
        }
        self.shot_check = Instant::now();
        let dir = screenshot_dir();
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let shot = ["Screenshot", "Screen Shot", "Captura de Tela", "Captura de tela"].iter().any(|k| name.starts_with(k));
            let p = e.path();
            if !shot || !is_image(&p) {
                continue;
            }
            let Ok(m) = e.metadata().and_then(|m| m.modified()) else { continue };
            if m > self.shot_seen && best.as_ref().is_none_or(|b| m > b.0) {
                best = Some((m, p));
            }
        }
        if let Some((m, p)) = best {
            self.shot_seen = m;
            self.fresh_shot = Some((p, Instant::now()));
            cx.notify();
        }
    }

    /// One click on the offered screenshot: its path goes into the prompt.
    fn use_fresh_shot(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((p, _)) = self.fresh_shot.take() else { return };
        if let Some(v) = self.session(id).and_then(|s| s.term()).cloned() {
            v.read(cx).insert_paths(std::slice::from_ref(&p));
        }
        self.add_shots(id, vec![p], cx);
    }

    // ---------- voice ----------

    fn toggle_voice(&mut self, cx: &mut Context<Self>) {
        match self.voice.state {
            voice::State::Idle => self.voice.start(self.active),
            voice::State::Recording { .. } => self.finish_voice(cx),
        }
        cx.notify();
    }

    /// Push-to-talk: pressing starts, releasing sends.
    fn voice_down(&mut self, cx: &mut Context<Self>) {
        if matches!(self.voice.state, voice::State::Idle) {
            self.voice.start(self.active);
            cx.notify();
        }
    }

    fn voice_up(&mut self, cx: &mut Context<Self>) {
        if matches!(self.voice.state, voice::State::Recording { .. }) {
            self.finish_voice(cx);
            cx.notify();
        }
    }

    fn finish_voice(&mut self, cx: &mut Context<Self>) {
        {
            {
                // The text lands where you were when you started talking, even if you've
                // moved on (and maybe started another recording) by the time it's ready.
                let target = self.voice.target;
                if let Some(file) = self.voice.stop() {
                    let task = cx.background_executor().spawn(async move { voice::transcribe(file) });
                    cx.spawn(async move |this, cx| {
                        let res = task.await;
                        let _ = this.update(cx, |this, cx| {
                            this.voice.busy = this.voice.busy.saturating_sub(1);
                            match res {
                                Ok(text) => {
                                    let id = if this.session(target).and_then(|s| s.term()).is_some() { target } else { this.active };
                                    if let Some(v) = this.session(id).and_then(|s| s.term()) {
                                        v.read(cx).paste(&text);
                                    }
                                }
                                Err(e) => this.voice.fail(e),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
        }
    }

    fn arrange_grid(&mut self, cx: &mut Context<Self>) {
        if let Some(wi) = self.cur_ws() {
            let w = &mut self.workspaces[wi];
            if let Some(l) = &w.layout {
                let mut ids = vec![];
                l.leaves(&mut ids);
                w.layout = Some(Node::grid(&ids));
                w.zoom = None;
            }
        }
        cx.notify();
    }

    fn set_name(&mut self, id: u64, name: Option<SharedString>) {
        if let Some(i) = self.idx(id) {
            self.sessions[i].name = name;
        }
    }

    /// Types a command into a fresh shell once it's ready, without pressing Enter.
    fn type_later(&self, id: u64, text: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(900)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(v) = this.session(id).and_then(|s| s.term()) {
                    v.read(cx).write(text.into_bytes());
                }
            });
        })
        .detach();
    }

    /// The browser pane `velvet web` means: the one picked, else the last one opened.
    fn web_pane(&self) -> Option<u64> {
        let is_web = |id: u64| self.session(id).is_some_and(|s| matches!(s.kind, Kind::Web(_)));
        self.web_use.filter(|&id| is_web(id)).or_else(|| self.sessions.iter().rev().find(|s| matches!(s.kind, Kind::Web(_))).map(|s| s.id))
    }

    fn web_view(&self, id: u64) -> Option<&WebView> {
        match self.session(id) {
            Some(Session { kind: Kind::Web(w), .. }) => Some(w),
            _ => None,
        }
    }

    fn sync_web_focus(&self) {
        let allowed = if self.editing.is_none() && self.menu == Menu::None {
            self.web_view(self.active).map(|w| w.view_id()).unwrap_or(0)
        } else {
            0
        };
        web::set_active_web(allowed);
    }

    /// Places a pane opened by an agent without changing the tab, zoom, or mode the user is on.
    fn place_for_agent(&mut self, id: u64, dir: Option<Dir>, from: Option<u64>, back: u64, window: &mut Window, cx: &mut Context<Self>) {
        let saved_edit = self.editing.clone();
        let saved_menu = self.menu;
        if let Some(f) = from.filter(|f| self.session(*f).is_some()) {
            self.active = f;
        }
        let wi = self.cur_ws();
        let saved_zoom = wi.and_then(|i| self.workspaces[i].zoom);
        let saved_browse = wi.and_then(|i| self.workspaces[i].browse.as_ref().map(|b| b.0));
        let saved_floats: Option<Vec<(u64, bool)>> = wi.map(|i| self.workspaces[i].floats.iter().map(|f| (f.id, f.minimized)).collect());
        let focus_only = wi.is_some_and(|i| self.workspaces[i].floats.iter().any(|f| f.tiled && f.minimized));
        self.place(id, dir, window, cx);
        if let Some(i) = wi.filter(|&i| i < self.workspaces.len()) {
            if let Some(old_web) = saved_browse.filter(|&w| self.session(w).is_some()) {
                if let Some(b) = self.workspaces[i].browse.as_mut() {
                    b.0 = old_web;
                    self.workspaces[i].layout = Some(Node::Leaf(old_web));
                }
            }
            if let Some(fl) = &saved_floats {
                if self.workspaces[i].browse.is_some() {
                    for f in self.workspaces[i].floats.iter_mut() {
                        if let Some(&(_, min)) = fl.iter().find(|&&(fid, _)| fid == f.id) {
                            f.minimized = min;
                        } else if f.id == id && back != id {
                            f.minimized = true;
                        }
                    }
                }
            }
            if focus_only && back != id {
                self.minimize(id, window, cx);
            }
        }
        if self.session(back).is_some() {
            self.select(back, window, cx);
        }
        if let Some(i) = wi.filter(|&i| i < self.workspaces.len()) {
            if let Some(z) = saved_zoom.filter(|&z| self.session(z).is_some()) {
                self.workspaces[i].zoom = Some(z);
            }
        }
        self.editing = saved_edit;
        self.menu = saved_menu;
        self.sync_web_focus();
    }

    fn web_steps(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_web_focus();
        // Answers that came back from pages.
        let mut i = 0;
        while i < self.web_wait.len() {
            let (id, _, until) = &self.web_wait[i];
            if let Some(r) = web::take_result(*id) {
                let (_, tx, _) = self.web_wait.remove(i);
                let _ = tx.send(r);
            } else if Instant::now() > *until {
                let (_, tx, _) = self.web_wait.remove(i);
                let e = web::take_last_error();
                let _ = tx.send(Err(if e.is_empty() { "the page didn't answer (still loading?)".into() } else { e }));
            } else {
                i += 1;
            }
        }
        let jobs: Vec<crate::webagent::Job> = self.team.lock().map(|mut r| std::mem::take(&mut r.web)).unwrap_or_default();
        if jobs.is_empty() {
            return;
        }
        use crate::webagent::Op;
        for job in jobs {
            let none = || Err::<String, String>("no browser open (velvet web open <url>)".into());
            let pane = self.web_pane();
            let r = match job.op {
                Op::Open { url, new } => match pane.filter(|_| !new) {
                    Some(id) => {
                        if let Some(w) = self.web_view(id) {
                            w.load(&url);
                        }
                        self.web_use = Some(id);
                        Ok(id.to_string())
                    }
                    None => {
                        // Beside the agent that asked, and the keyboard stays with you.
                        let back = self.active;
                        match WebView::new(window, &url) {
                            Some(wv) => {
                                let id = self.fresh_id();
                                self.sessions.push(Session { id, ws: 0, kind: Kind::Web(wv), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: None });
                                self.place_for_agent(id, None, job.from, back, window, cx);
                                self.web_use = Some(id);
                                cx.notify();
                                Ok(id.to_string())
                            }
                            None => Err("couldn't open a browser".into()),
                        }
                    }
                },
                Op::Js(body) => match pane.and_then(|p| self.web_view(p)) {
                    Some(w) if w.asleep() => {
                        // It was napping: wake it; the command waits for the page and asks again.
                        w.wake();
                        Err("WAKING".into())
                    }
                    Some(w) => {
                        let id = self.web_job + 1;
                        w.run_js(id, &body);
                        self.web_job = id;
                        self.web_wait.push((id, job.reply, Instant::now() + Duration::from_secs(25)));
                        continue;
                    }
                    None => none(),
                },
                Op::Shot(path) => match pane.and_then(|p| self.web_view(p)) {
                    Some(w) => {
                        let id = self.web_job + 1;
                        w.snapshot(id, &path);
                        self.web_job = id;
                        self.web_wait.push((id, job.reply, Instant::now() + Duration::from_secs(12)));
                        continue;
                    }
                    None => none(),
                },
                Op::Click(x, y) => match pane.and_then(|p| self.web_view(p)) {
                    Some(w) => {
                        w.click_at(x, y);
                        Ok(String::new())
                    }
                    None => none(),
                },
                Op::Back | Op::Forward | Op::Reload => match pane.and_then(|p| self.web_view(p)) {
                    Some(w) => {
                        match job.op {
                            Op::Back => w.back(),
                            Op::Forward => w.forward(),
                            _ => w.reload(),
                        }
                        Ok(String::new())
                    }
                    None => none(),
                },
                Op::State => match pane.and_then(|p| self.web_view(p)) {
                    Some(w) => Ok(format!("{}\t{}\t{}", w.url(), w.title(), if w.loading() { 1 } else { 0 })),
                    None => none(),
                },
                Op::Cookies(c) => {
                    let n = crate::cookies::install(&c);
                    // Pages already open pick the logins up.
                    for s in &self.sessions {
                        if let Kind::Web(w) = &s.kind {
                            w.reload();
                        }
                    }
                    Ok(n.to_string())
                }
                Op::Use(n) => {
                    if self.web_view(n).is_some() {
                        self.web_use = Some(n);
                        Ok(format!("using browser pane {n}"))
                    } else {
                        Err(format!("pane {n} isn't a browser (velvet web tabs)"))
                    }
                }
                Op::Ui { verb, pane, rest } => self.ui_op(&verb, pane, rest, job.from, window, cx),
                Op::CloseTab(n) => match n.or(pane).filter(|id| self.web_view(*id).is_some()) {
                    Some(id) => {
                        self.close(id, window, cx);
                        if self.web_use == Some(id) {
                            self.web_use = None;
                        }
                        Ok(format!("closed tab {id}"))
                    }
                    None => none(),
                },
                Op::Show(n) => {
                    if self.web_view(n).is_none() {
                        Err(format!("pane {n} isn't a browser (velvet web tabs)"))
                    } else {
                        self.web_use = Some(n);
                        cx.notify();
                        Ok(format!("using browser pane {n}"))
                    }
                }
                Op::Tabs => {
                    let cur = self.web_pane();
                    let list: Vec<String> = self
                        .sessions
                        .iter()
                        .filter_map(|s| match &s.kind {
                            Kind::Web(w) => Some(format!("{}{}\t{}\t{}{}", if Some(s.id) == cur { "* " } else { "  " }, s.id, w.url(), w.title(), if w.asleep() { "\t(asleep, saving memory)" } else { "" })),
                            _ => None,
                        })
                        .collect();
                    Ok(if list.is_empty() { "no browser open (velvet web open <url>)".into() } else { list.join("\n") })
                }
            };
            let _ = job.reply.send(r);
        }
        self.sync_web_focus();
        if self.editing.is_none() && self.menu == Menu::None {
            if let Some(v) = self.session(self.active).and_then(|s| s.term()) {
                v.read(cx).focus(window);
            }
        }
    }

    /// `velvet canvas …`: the board of the active pane (ui_op points it at the asker).
    fn canvas_op(&mut self, rest: &[String], from: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        let near_at = rest.iter().position(|a| a == "--near");
        let near = near_at.and_then(|i| rest.get(i + 1)).and_then(|v| v.parse::<u64>().ok()).or(from);
        let args: Vec<&String> = rest.iter().enumerate().filter(|(i, a)| !a.starts_with("--") && Some(*i) != near_at.map(|n| n + 1)).map(|(_, a)| a).collect();
        let sub = args.first().map(|s| s.to_lowercase()).unwrap_or_default();
        let on = self.board_on();
        let id_at = |k: usize| args.get(k).and_then(|v| v.parse::<u64>().ok());
        match sub.as_str() {
            "" | "toggle" => {
                self.toggle_canvas(window, cx);
                Ok(if self.board_on() { "canvas on: the panes are cards on an endless board".into() } else { "back to the grid".into() })
            }
            "on" | "off" => {
                if on != (sub == "on") {
                    self.toggle_canvas(window, cx);
                }
                Ok(format!("canvas {sub}"))
            }
            "link" | "unlink" => {
                let (Some(a), Some(b)) = (id_at(1), id_at(2)) else { return Err("velvet canvas link <pane|item> <pane|item>".into()) };
                if !on {
                    self.toggle_canvas(window, cx);
                }
                let wi = self.cur_ws().ok_or("no workspace")?;
                let has = self.workspaces[wi].board.links.iter().any(|l| *l == (a, b) || *l == (b, a));
                if has != (sub == "link") {
                    self.toggle_link(a, b, cx);
                }
                Ok(format!("{sub}ed {a} and {b}"))
            }
            "note" | "nota" => {
                let text = args[1..].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
                if text.is_empty() {
                    return Err("velvet canvas note \"text\" [--near <pane>]".into());
                }
                if !on {
                    self.toggle_canvas(window, cx);
                }
                let id = self.board_add(CKind::Note(text), near, None, cx).ok_or("no workspace")?;
                Ok(format!("note {id} on the canvas"))
            }
            "edit" | "editar" | "text" | "texto" => {
                // velvet canvas edit <note|part> "new text": a status board changes without moving.
                let Some(id) = id_at(1) else { return Err("velvet canvas edit <note|part> \"text\"".into()) };
                let text = args[2..].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
                if text.trim().is_empty() {
                    return Err("what text? velvet canvas edit <id> \"text\"".into());
                }
                let wi = self.cur_ws().ok_or("no workspace")?;
                let it = self.workspaces[wi].board.items.iter_mut().find(|i| i.id == id).ok_or("no note or part with that id here (velvet canvas list)")?;
                match &mut it.kind {
                    CKind::Note(t) | CKind::Frame(t, _) => *t = text,
                    _ => return Err("only a note or a part has text".into()),
                }
                cx.notify();
                Ok(format!("edited {id}"))
            }
            "add" | "image" | "img" | "video" | "file" => {
                let Some(f) = args.get(1) else { return Err("velvet canvas add <file> [--near <pane>]".into()) };
                let path = PathBuf::from(shellexpand_home(f));
                if !path.exists() {
                    return Err(format!("no file at {}", path.display()));
                }
                if !on {
                    self.toggle_canvas(window, cx);
                }
                let id = self.board_add(board_kind(&path), near, None, cx).ok_or("no workspace")?;
                Ok(format!("item {id} on the canvas"))
            }
            "remove" | "rm" => {
                if let Some(g) = args.get(1).and_then(|w| kind_word(w)) {
                    let wi = self.cur_ws().ok_or("no workspace")?;
                    if g == "drawings" {
                        let n = self.workspaces[wi].board.strokes.len();
                        self.workspaces[wi].board.strokes.clear();
                        cx.notify();
                        return Ok(format!("{n} drawing(s) removed"));
                    }
                    let ids: Vec<u64> = self.workspaces[wi].board.items.iter().filter(|i| ckind_group(&i.kind) == g).map(|i| i.id).collect();
                    for id in &ids {
                        self.board_remove(*id, cx);
                    }
                    return Ok(format!("{} {g} removed", ids.len()));
                }
                let Some(id) = id_at(1) else { return Err("velvet canvas remove <item|images|videos|notes|drawings>".into()) };
                self.board_remove(id, cx);
                Ok(format!("removed {id}"))
            }
            "clear" => {
                if let Some(wi) = self.cur_ws() {
                    let bd = &mut self.workspaces[wi].board;
                    bd.items.clear();
                    bd.links.retain(|l| l.0 < ITEM_BASE && l.1 < ITEM_BASE);
                }
                cx.notify();
                Ok("notes, pictures and videos cleared".into())
            }
            "list" | "ls" => {
                let Some(wi) = self.cur_ws() else { return Ok("no workspace".into()) };
                let bd = &self.workspaces[wi].board;
                let (pan, k) = (bd.pan, bd.k());
                // Where it sits in board points (the numbers `move`/`resize` take).
                let at = |b: &Bounds<Pixels>| format!("at {:.0},{:.0} size {:.0}x{:.0}", f32::from(b.origin.x - pan.x) / k, f32::from(b.origin.y - pan.y) / k, f32::from(b.size.width) / k, f32::from(b.size.height) / k);
                let mut out = vec![format!("canvas {}", if bd.on { "on" } else { "off" })];
                for it in &bd.items {
                    let first = |t: &str| t.lines().next().unwrap_or("").to_string();
                    out.push(match &it.kind {
                        CKind::Note(t) => format!("  {}\tnote\t{}\t{}", it.id, at(&it.b), first(t)),
                        CKind::Image(p) => format!("  {}\timage\t{}\t{}", it.id, at(&it.b), p.display()),
                        CKind::Video(p, _) => format!("  {}\tvideo\t{}\t{}", it.id, at(&it.b), p.display()),
                        CKind::Frame(t, _) => format!("  {}\tpart\t{}\t{t}", it.id, at(&it.b)),
                        CKind::Channel(t) => format!("  {}\tchannel\t{}\t#{t}", it.id, at(&it.b)),
                    });
                }
                for f in &self.workspaces[wi].floats {
                    out.push(format!("  {}\tpane\t{}{}", f.id, at(&f.b), if f.minimized { " (minimized)" } else { "" }));
                }
                out.push(format!("  zoom {:.0}%", bd.k() * 100.0));
                out.push(format!("  drawings {} · pen {} {} {}", bd.strokes.len(), if bd.pen { "on" } else { "off" }, INK_NAMES[bd.pen_color], ["fina", "média", "grossa"][bd.pen_size.min(2)]));
                if !bd.hidden.is_empty() {
                    out.push(format!("  hidden: {}", bd.hidden.join(", ")));
                }
                for l in &bd.links {
                    out.push(format!("  link {} → {}", l.0, l.1));
                }
                Ok(out.join("\n"))
            }
            "fit" | "all" => {
                if !on {
                    self.toggle_canvas(window, cx);
                }
                self.board_fit(cx);
                Ok("everything in view".into())
            }
            "arrange" | "organize" | "tree" => {
                if !on {
                    self.toggle_canvas(window, cx);
                }
                self.board_arrange(cx);
                Ok("organized: leaders on top, the ones they opened under them".into())
            }
            "zoom" => {
                let pct = args.get(1).and_then(|v| v.trim_end_matches('%').parse::<f32>().ok()).ok_or("velvet canvas zoom <percent>")?;
                let wi = self.cur_ws().ok_or("no workspace")?;
                let k = self.workspaces[wi].board.k();
                let c = self.content.center();
                self.board_zoom(c, (pct / 100.0) / k, cx);
                Ok(format!("zoom {:.0}%", self.workspaces[wi].board.k() * 100.0))
            }
            "frame" | "part" | "stage" => {
                let title = args[1..].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
                if !on {
                    self.toggle_canvas(window, cx);
                }
                let wi = self.cur_ws().ok_or("no workspace")?;
                let n = self.workspaces[wi].board.items.iter().filter(|i| matches!(i.kind, CKind::Frame(..))).count();
                let hue = [28., 200., 140., 280., 50., 330.][n % 6];
                // Around the panes listed with --around 5,6,7 (or --near one), else in the middle.
                let around: Vec<u64> = rest.iter().position(|a| a == "--around").and_then(|i| rest.get(i + 1)).map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_else(|| near.into_iter().collect());
                let title = title.split_whitespace().filter(|w| !w.split(',').all(|x| x.parse::<u64>().is_ok())).collect::<Vec<_>>().join(" ");
                let rects: Vec<Bounds<Pixels>> = around.iter().filter_map(|&p| self.board_rect(wi, p)).collect();
                let id = self.board_add(CKind::Frame(title, hue), None, None, cx).ok_or("no workspace")?;
                if let Some(first) = rects.first().copied() {
                    let k = self.workspaces[wi].board.k();
                    let all = rects.iter().fold(first, |a, b| a.union(b));
                    let pad = px(28. * k);
                    if let Some(it) = self.workspaces[wi].board.items.iter_mut().find(|i| i.id == id) {
                        it.b = Bounds::new(point(all.origin.x - pad, all.origin.y - pad - px(12.)), gpui::size(all.size.width + pad * 2.0, all.size.height + pad * 2.0 + px(12.)));
                    }
                }
                Ok(format!("part {id} on the canvas"))
            }
            "show" | "mostrar" | "mostra" | "hide" | "esconder" | "esconde" | "only" | "so" | "só" | "apenas" => {
                let words: Vec<String> = args[1..].iter().map(|s| s.to_lowercase()).collect();
                let all = words.iter().any(|w| matches!(w.as_str(), "all" | "tudo" | "everything" | "todos"));
                let kinds: Vec<&'static str> = if all { KIND_GROUPS.to_vec() } else { words.iter().filter_map(|w| kind_word(w)).collect() };
                if kinds.is_empty() {
                    return Err("which? velvet canvas show|hide|only images videos notes parts channels drawings (or all)".into());
                }
                if !on {
                    self.toggle_canvas(window, cx);
                }
                let wi = self.cur_ws().ok_or("no workspace")?;
                let bd = &mut self.workspaces[wi].board;
                match sub.as_str() {
                    "show" | "mostrar" | "mostra" => bd.hidden.retain(|h| !kinds.contains(h)),
                    "hide" | "esconder" | "esconde" => {
                        for k in kinds {
                            if !bd.hidden.contains(&k) {
                                bd.hidden.push(k);
                            }
                        }
                    }
                    // Only these: the other things you add hide (parts and channels stay, they're the structure).
                    _ => {
                        bd.hidden = ["notes", "images", "videos", "drawings"].into_iter().filter(|g| !kinds.contains(g)).collect();
                    }
                }
                let hidden = bd.hidden.join(", ");
                cx.notify();
                Ok(if hidden.is_empty() { "showing everything".into() } else { format!("hidden: {hidden} (velvet canvas show all brings them back)") })
            }
            "pen" | "caneta" | "draw" | "desenhar" => {
                let wi = self.cur_ws().ok_or("no workspace")?;
                if !on {
                    self.toggle_canvas(window, cx);
                }
                let bd = &mut self.workspaces[wi].board;
                let mut msg = vec![];
                for w in args[1..].iter().map(|s| s.to_lowercase()) {
                    match w.as_str() {
                        "off" | "desliga" => bd.pen = false,
                        "fina" | "thin" | "fino" => bd.pen_size = 0,
                        "media" | "média" | "medium" | "normal" => bd.pen_size = 1,
                        "grossa" | "thick" | "grosso" | "marca-texto" => bd.pen_size = 2,
                        c => match INK_NAMES.iter().position(|n| *n == c).or(match c { "black" | "branco" | "white" | "tinta" => Some(0), "red" => Some(1), "orange" => Some(2), "yellow" => Some(3), "green" => Some(4), "blue" => Some(5), "purple" => Some(6), _ => None }) {
                            Some(i) => bd.pen_color = i,
                            None => msg.push(format!("não conheço '{c}'")),
                        },
                    }
                }
                if !args[1..].iter().any(|a| a.as_str() == "off" || a.as_str() == "desliga") {
                    bd.pen = true;
                    bd.eraser = false;
                }
                cx.notify();
                let state = format!("pen {} · {} · {}", if bd.pen { "on" } else { "off" }, INK_NAMES[bd.pen_color], ["fina", "média", "grossa"][bd.pen_size.min(2)]);
                Ok(if msg.is_empty() { state } else { format!("{state} ({}; cores: {})", msg.join(", "), INK_NAMES.join(" ")) })
            }
            "erase" | "apagar" | "ink" | "undo" | "desfazer" => {
                let wi = self.cur_ws().ok_or("no workspace")?;
                let bd = &mut self.workspaces[wi].board;
                let n = if matches!(sub.as_str(), "undo" | "desfazer") {
                    bd.strokes.pop().map(|_| 1).unwrap_or(0)
                } else {
                    let n = bd.strokes.len();
                    bd.strokes.clear();
                    n
                };
                bd.eraser = false;
                cx.notify();
                Ok(format!("{n} drawing(s) removed"))
            }
            "bring" | "trazer" | "traz" | "put" | "colocar" => {
                let ids: Vec<u64> = args[1..].iter().filter_map(|v| v.parse().ok()).collect();
                if ids.is_empty() {
                    return Err("velvet canvas bring <pane>… (panes from other workspaces come onto this board)".into());
                }
                if !on {
                    self.toggle_canvas(window, cx);
                }
                let mut done = vec![];
                for id in ids {
                    if self.session(id).is_none() {
                        continue;
                    }
                    self.board_bring(id, window, cx);
                    done.push(id.to_string());
                }
                Ok(format!("on this canvas now: {}", done.join(", ")))
            }
            "move" | "mover" | "resize" => {
                let Some(id) = id_at(1) else { return Err("velvet canvas move <pane|item> x y  ·  resize <pane|item> w h  (points, from the board's top left)".into()) };
                let n: Vec<f32> = args[2..].iter().filter_map(|v| v.parse().ok()).collect();
                let (Some(&a), Some(&b)) = (n.first(), n.get(1)) else { return Err("two numbers: x y (or w h)".into()) };
                let wi = self.cur_ws().ok_or("no workspace")?;
                let w = &mut self.workspaces[wi];
                // Board points: the same at any zoom or pan (what `list` prints).
                let (pan, k) = (w.board.pan, w.board.k());
                let r = w.floats.iter_mut().find(|f| f.id == id).map(|f| &mut f.b).or_else(|| w.board.items.iter_mut().find(|i| i.id == id).map(|i| &mut i.b)).ok_or("that isn't on this canvas (velvet canvas bring it first)")?;
                if sub == "resize" {
                    r.size = gpui::size(px(a.max(120.) * k), px(b.max(60.) * k));
                } else {
                    r.origin = point(pan.x + px(a * k), pan.y + px(b * k));
                }
                cx.notify();
                Ok(format!("{sub}d {id}"))
            }
            _ => Err("velvet canvas [on|off] | fit | arrange | zoom <percent> | frame \"name\" [--near <pane>] | link <a> <b> | unlink <a> <b> | note \"text\" [--near <pane>] | edit <id> \"text\" | add <file> [--near <pane>] | remove <item|images|videos|notes…> | clear | list | show|hide|only <images videos notes parts channels drawings|all> | pen [cor] [fina|média|grossa|off] | erase | undo | bring <pane>… | move <id> x y | resize <id> w h".into()),
        }
    }

    /// `velvet new/size/float/…` from an agent: Velvet's own controls, no clicking needed.
    fn ui_op(&mut self, verb: &str, pane: Option<u64>, rest: Vec<String>, from: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        let flag = |f: &str| rest.iter().any(|a| a == f);
        let words: Vec<&String> = rest.iter().filter(|a| !a.starts_with("--")).collect();
        let nums: Vec<f32> = words.iter().filter_map(|w| w.trim_end_matches('%').parse::<f32>().ok()).collect();
        let need = |p: Option<u64>| p.filter(|id| self.session(*id).is_some()).ok_or_else(|| "which pane? (velvet who)".to_string());
        let float_of = |this: &mut Self, id: u64| -> Option<(usize, usize)> {
            let wi = this.session(id).and_then(|s| this.ws_idx(s.ws))?;
            let fi = this.workspaces[wi].floats.iter().position(|f| f.id == id)?;
            Some((wi, fi))
        };
        match verb {
            "new" => {
                let kind = words.first().map(|w| w.to_lowercase()).unwrap_or_else(|| "terminal".into());
                let known = matches!(kind.as_str(), "terminal" | "term" | "shell" | "browser" | "web") || AGENTS.iter().any(|a| a.cmd == kind || a.name.eq_ignore_ascii_case(&kind));
                let skip = if known && !words.is_empty() { 1 } else { 0 };
                // --role "what it's for": the agent opens knowing it, and the card shows it.
                let role_at = rest.iter().position(|a| a == "--role");
                let role = role_at.and_then(|i| rest.get(i + 1)).cloned().filter(|r| !r.trim().is_empty());
                let text = words[skip..].iter().filter(|w| role.as_ref() != Some(**w)).map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
                let kind = if known { kind } else { "terminal".into() };
                let back = self.active;
                // Opens next to whoever asked (on the canvas: under it, cabled to it).
                if let Some(f) = from.filter(|f| self.session(*f).is_some()) {
                    self.active = f;
                    self.board_parent = Some(f);
                }
                let is_agent = !matches!(kind.as_str(), "browser" | "web" | "terminal" | "term" | "shell");
                let text = match (&role, is_agent) {
                    (Some(r), true) => {
                        let boss = from.and_then(|f| self.session(f)).map(|s| format!(" Quem te abriu foi o pane {} \"{}\" (velvet send {} \"…\" pra falar com ele).", s.id, s.title(cx), s.id)).unwrap_or_default();
                        let task = if text.is_empty() { "Se apresente em uma linha e espere a primeira tarefa.".to_string() } else { format!("Primeira tarefa: {text}") };
                        format!("Seu papel neste time: {r}.{boss} Rode `velvet who` pra ver os outros panes. {task}")
                    }
                    _ => text,
                };
                let dir = if flag("--below") { Some(Dir::Col) } else if flag("--right") { Some(Dir::Row) } else { None };
                let id = match kind.as_str() {
                    "browser" | "web" => {
                        let url = if text.is_empty() { "about:blank".to_string() } else { web::normalize(&text) };
                        let Some(wv) = WebView::new(window, &url) else {
                            self.board_parent = None;
                            self.active = back;
                            return Err("couldn't open a browser".into());
                        };
                        let id = self.fresh_id();
                        self.sessions.push(Session { id, ws: 0, kind: Kind::Web(wv), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: None });
                        self.place_for_agent(id, dir, from, back, window, cx);
                        self.web_use = Some(id);
                        id
                    }
                    "terminal" | "term" | "shell" => {
                        let cwd = self.active_cwd(cx);
                        let id = self.spawn_term(cwd, (!text.is_empty()).then(|| text.clone()), window, cx);
                        self.place_for_agent(id, dir, from, back, window, cx);
                        id
                    }
                    a => {
                        let ai = AGENTS.iter().position(|x| x.cmd == a || x.name.eq_ignore_ascii_case(a)).unwrap();
                        let saved_edit = self.editing.clone();
                        let saved_menu = self.menu;
                        let wi = self.cur_ws();
                        let saved_zoom = wi.and_then(|i| self.workspaces[i].zoom);
                        let Some(id) = self.launch_agent_with(ai, None, (!text.is_empty()).then(|| text.clone()), window, cx) else {
                            self.board_parent = None;
                            self.active = back;
                            return Err("couldn't start it".into());
                        };
                        if let Some(d) = dir {
                            let _ = d;
                        }
                        if self.session(back).is_some() && back != id {
                            self.select(back, window, cx);
                        }
                        if let Some(i) = wi.filter(|&i| i < self.workspaces.len()) {
                            if let Some(z) = saved_zoom.filter(|&z| self.session(z).is_some()) {
                                self.workspaces[i].zoom = Some(z);
                            }
                        }
                        self.editing = saved_edit;
                        self.menu = saved_menu;
                        id
                    }
                };
                self.board_parent = None;
                if let Some(i) = self.idx(id) {
                    if role.is_some() {
                        self.sessions[i].role = role.clone();
                    }
                }
                // Off the canvas too: who opened whom is kept, so the canvas shows the hierarchy.
                if let (Some(f), Some(wi)) = (from.filter(|&f| f != id), self.session(id).and_then(|s| self.ws_idx(s.ws))) {
                    let same = self.session(f).is_some_and(|s| self.ws_idx(s.ws) == Some(wi));
                    let links = &mut self.workspaces[wi].board.links;
                    if same && !links.iter().any(|l| *l == (f, id) || *l == (id, f)) {
                        links.push((f, id));
                    }
                }
                if flag("--float") {
                    self.detach(id, None);
                }
                // The user keeps typing where they were.
                if self.session(back).is_some() && self.active != back {
                    self.select(back, window, cx);
                }
                self.sync_web_focus();
                cx.notify();
                Ok(format!("opened pane {id} ({kind})"))
            }
            "role" | "papel" => {
                // velvet role [pane] "text": what that pane is for (no text: read it).
                let id = need(pane.or(from))?;
                let text = words.iter().filter(|w| w.parse::<u64>().ok() != Some(id)).map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
                let i = self.idx(id).ok_or("no such pane")?;
                if text.trim().is_empty() {
                    return Ok(self.sessions[i].role.clone().unwrap_or_else(|| "(no role yet)".into()));
                }
                self.sessions[i].role = Some(text.trim().to_string());
                cx.notify();
                Ok(format!("pane {id}: {}", text.trim()))
            }
            "canvas" | "board" => {
                // On the asker's own board, wherever the user clicked meanwhile.
                let back = self.active;
                if let Some(f) = from.filter(|f| self.session(*f).is_some()) {
                    self.active = f;
                }
                let r = self.canvas_op(&rest, from, window, cx);
                if self.session(back).is_some() {
                    self.active = back;
                }
                r
            }
            "size" => {
                let id = need(pane)?;
                let Some(&v) = nums.first() else { return Err("how big? velvet size <pane> 60%  (or w h in points for a floating one)".into()) };
                if let Some((wi, fi)) = float_of(self, id) {
                    let f = &mut self.workspaces[wi].floats[fi];
                    let h = nums.get(1).copied().unwrap_or(f32::from(f.b.size.height));
                    f.b.size = gpui::size(px(v.max(280.)), px(h.max(170.)));
                    cx.notify();
                    return Ok(format!("pane {id} is now {v}x{h}"));
                }
                let r = if v > 1.0 { v / 100.0 } else { v };
                let want = if flag("--width") { Some(Dir::Row) } else if flag("--height") { Some(Dir::Col) } else { None };
                let wi = self.session(id).and_then(|s| self.ws_idx(s.ws)).ok_or("that pane isn't on screen")?;
                let ok = self.workspaces[wi].layout.as_mut().is_some_and(|l| l.share(id, want, r));
                cx.notify();
                if ok { Ok(format!("pane {id} now takes {:.0}% of its split", r * 100.0)) } else { Err("that pane has nothing beside it to share with (or not that way)".into()) }
            }
            "float" => {
                let id = need(pane)?;
                if float_of(self, id).is_none() {
                    self.detach(id, None);
                }
                if let (Some(&w), Some(&h), Some((wi, fi))) = (nums.first(), nums.get(1), float_of(self, id)) {
                    self.workspaces[wi].floats[fi].b.size = gpui::size(px(w.max(280.)), px(h.max(170.)));
                }
                cx.notify();
                Ok(format!("pane {id} is floating"))
            }
            "move" => {
                let id = need(pane)?;
                let (Some(&x), Some(&y)) = (nums.first(), nums.get(1)) else { return Err("where? velvet move <pane> x y (points from the window's top-left)".into()) };
                let (wi, fi) = float_of(self, id).ok_or("only a floating pane moves (velvet float it first)")?;
                self.workspaces[wi].floats[fi].b.origin = point(px(x), px(y));
                cx.notify();
                Ok(format!("pane {id} moved to {x},{y}"))
            }
            "dock" => {
                let id = need(pane)?;
                let back = self.active;
                let wi = self.session(id).and_then(|s| self.ws_idx(s.ws));
                let saved_zoom = wi.and_then(|i| self.workspaces[i].zoom);
                self.dock_back(id, window, cx);
                if self.session(back).is_some() && self.active != back {
                    self.select(back, window, cx);
                }
                if let Some(i) = wi.filter(|&i| i < self.workspaces.len()) {
                    if let Some(z) = saved_zoom.filter(|&z| self.session(z).is_some()) {
                        self.workspaces[i].zoom = Some(z);
                    }
                }
                Ok(format!("pane {id} is back in the layout"))
            }
            "min" | "minimize" => {
                let id = need(pane)?;
                self.minimize(id, window, cx);
                Ok(format!("pane {id} minimized"))
            }
            "zoom" => {
                let id = need(pane)?;
                if self.web_view(id).is_some() && self.active != id {
                    return Ok(format!("pane {id} is ready"));
                }
                self.toggle_zoom(id, cx);
                Ok(format!("zoom toggled on pane {id}"))
            }
            "focus" => {
                let id = need(pane)?;
                if self.web_view(id).is_some() {
                    self.web_use = Some(id);
                    return Ok(format!("using browser pane {id}"));
                }
                self.select(id, window, cx);
                cx.notify();
                Ok(format!("pane {id} is in front"))
            }
            "close" => {
                let id = need(pane)?;
                if from == Some(id) && !flag("--yes") {
                    return Err("that's you; add --yes to close your own pane".into());
                }
                self.close(id, window, cx);
                Ok(format!("closed pane {id}"))
            }
            "browser-mode" => {
                let back = self.active;
                let on = self.cur_ws().is_some_and(|w| self.workspaces[w].browse.is_some());
                let want = match words.first().map(|w| w.as_str()) {
                    Some("on") => true,
                    Some("off") => false,
                    _ => !on,
                };
                if want != on {
                    self.run(Action::Browse, window, cx);
                }
                if self.session(back).is_some() && self.active != back {
                    self.select(back, window, cx);
                }
                let now = self.cur_ws().is_some_and(|w| self.workspaces[w].browse.is_some());
                if now == want { Ok(format!("browser mode {}", if now { "on" } else { "off" })) } else { Err("no browser open (velvet new browser <url>)".into()) }
            }
            "channel" => {
                let name = words.first().map(|w| w.trim_start_matches('#').to_lowercase()).ok_or("which channel?")?;
                let gi = self.team.lock().ok().and_then(|r| r.groups.iter().position(|g| g.name.to_lowercase() == name)).ok_or_else(|| format!("no channel #{name} (create it with velvet group {name} me)"))?;
                if !(self.menu == Menu::Channel && self.chan.to_lowercase() == name) {
                    self.run(Action::ChanOpen(gi), window, cx);
                }
                Ok(format!("#{name} is open on screen"))
            }
            "copy" => {
                let text = rest.join(" ");
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                Ok(format!("copied {} characters", text.chars().count()))
            }
            "paste" => Ok(cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()),
            "fullscreen" => {
                window.toggle_fullscreen();
                Ok("toggled full screen".into())
            }
            // Anything with a shortcut or a button: `velvet do <action>` (`velvet do list`).
            "do" => {
                let name = words.first().map(|w| w.to_lowercase().replace('-', "_")).unwrap_or_default();
                if name.is_empty() || name == "list" || name == "help" {
                    return Ok(DO_LIST.into());
                }
                let back = self.active;
                let saved_edit = self.editing.clone();
                if let Some(f) = from.filter(|f| self.session(*f).is_some()) {
                    if pane.is_none() {
                        self.active = f;
                    }
                }
                if let Some(p) = pane.filter(|p| self.session(*p).is_some()) {
                    self.active = p;
                }
                let a = match name.as_str() {
                    "font_bigger" | "bigger" => Action::FontSize(1),
                    "font_smaller" | "smaller" => Action::FontSize(-1),
                    "rename" => Action::Rename,
                    "float" => Action::Float,
                    "add_project" => Action::AddProject,
                    "notifications" | "bell" => Action::Bell,
                    "worktree" => Action::Worktree,
                    "refresh_usage" => Action::RefreshUsage,
                    n => action_of(n).ok_or_else(|| format!("no action \"{n}\"\n{DO_LIST}"))?,
                };
                if matches!(a, Action::Browser) {
                    let Some(wv) = WebView::new(window, "about:blank") else {
                        self.active = back;
                        return Err("couldn't open a browser".into());
                    };
                    let id = self.fresh_id();
                    self.sessions.push(Session { id, ws: 0, kind: Kind::Web(wv), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: None });
                    self.place_for_agent(id, None, from, back, window, cx);
                    self.web_use = Some(id);
                    cx.notify();
                    return Ok(format!("done: {name}"));
                }
                self.run(a, window, cx);
                if !matches!(a, Action::Next | Action::Prev | Action::Close) && self.session(back).is_some() && self.active != back {
                    self.select(back, window, cx);
                    self.editing = saved_edit;
                }
                cx.notify();
                Ok(format!("done: {name}"))
            }
            "project" => {
                let path = words.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
                let p = PathBuf::from(shellexpand_home(&path));
                if !p.is_dir() {
                    return Err(format!("no folder {path}"));
                }
                self.open_project(canon(p), window, cx);
                Ok(format!("opened project {path}"))
            }
            _ => Err(format!("unknown: {verb}")),
        }
    }

    fn open_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Blank until you type: a page loading underneath would grab the keys (Google focuses its box).
        let Some(wv) = WebView::new(window, "about:blank") else { return };
        let id = self.fresh_id();
        self.sessions.push(Session { id, ws: 0, kind: Kind::Web(wv), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: None });
        self.place(id, None, window, cx);
        if let Some(Session { kind: Kind::Web(w), .. }) = self.session(id) {
            w.release_keys();
        }
        self.editing = Some((id, String::new(), EditKind::Url));
    }

    fn close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let keep_active = (self.active != id).then_some(self.active);
        // Closing the page of browser mode puts the terminals back first.
        if self.browsing(id) {
            let other = self.session(id).and_then(|s| self.ws_idx(s.ws)).and_then(|wi| self.browse_tabs(wi).into_iter().filter(|&t| t != id).last());
            match other {
                Some(t) => self.browse_tab(t, window, cx),
                None => self.toggle_browse(id, window, cx),
            }
        }
        let Some(i) = self.idx(id) else { return };
        let s = self.sessions.remove(i);
        if let Some(v) = s.term() {
            v.read(cx).write(b"exit\r".to_vec());
        }
        if self.editing.as_ref().is_some_and(|e| e.0 == id) {
            self.editing = None;
        }
        let mut next = None;
        if let Some(wi) = self.ws_idx(s.ws) {
            let w = &mut self.workspaces[wi];
            w.layout = w.layout.take().and_then(|l| l.remove(id));
            w.floats.retain(|f| f.id != id);
            w.board.links.retain(|l| l.0 != id && l.1 != id);
            w.board.saved = w.board.saved.take().and_then(|l| l.remove(id));
            if w.zoom == Some(id) {
                w.zoom = None;
            }
            next = w.order().last().copied();
            if next.is_none() {
                self.workspaces.remove(wi);
            }
        }
        drop(s);
        if self.sessions.is_empty() {
            cx.quit();
            return;
        }
        if let Some(k) = keep_active.filter(|&k| self.session(k).is_some()) {
            if self.active != k {
                self.select(k, window, cx);
            }
        } else if self.active == id {
            let n = next.unwrap_or_else(|| self.sessions.last().unwrap().id);
            self.select(n, window, cx);
        }
        self.sync_web_focus();
        cx.notify();
    }

    fn select(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.idx(id) else { return };
        let changed = self.active != id;
        if changed {
            if let Some(e) = &self.editing {
                if e.0 != id {
                    self.commit_edit();
                }
            }
        }
        self.active = id;
        let is_web = matches!(self.sessions[i].kind, Kind::Web(_));
        let s = &mut self.sessions[i];
        s.attention = false;
        let ws = s.ws;
        if let Some(v) = s.term() {
            v.read(cx).focus(window);
            // A page you typed in still holds the keyboard (AppKit's first responder):
            // the terminal you picked takes it back, typing and ⌘V included.
            self.release_web_keys();
        } else if changed && self.editing.is_none() && self.menu == Menu::None {
            if let Kind::Web(w) = &self.sessions[i].kind {
                w.focus();
            }
        }
        if let Some(wi) = self.ws_idx(ws) {
            let w = &mut self.workspaces[wi];
            if is_web && w.browse.is_some() && !w.floats.iter().any(|f| f.id == id) {
                if let Some(b) = w.browse.as_mut() {
                    b.0 = id;
                }
                w.layout = Some(Node::Leaf(id));
                w.zoom = None;
            }
            if w.zoom.is_some_and(|z| z != id) && w.layout.as_ref().is_some_and(|l| l.contains(id)) {
                w.zoom = None;
            }
            if let Some(f) = w.floats.iter().position(|f| f.id == id) {
                let mut f = w.floats.remove(f);
                f.minimized = false;
                // Browser mode keeps one terminal open at a time, like a tab: the rest go to pills.
                if w.browse.is_some() {
                    for o in w.floats.iter_mut() {
                        o.minimized = true;
                    }
                }
                w.floats.push(f);
            }
        }
        self.sync_web_focus();
        cx.notify();
    }

    fn release_web_keys(&self) {
        if let Some(w) = self.sessions.iter().find_map(|s| match &s.kind { Kind::Web(w) => Some(w), _ => None }) {
            w.release_keys();
        }
    }

    /// Every session in sidebar order (workspace by workspace).
    fn ordered(&self) -> Vec<u64> {
        self.workspaces.iter().flat_map(|w| w.order()).collect()
    }

    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let o = self.ordered();
        if o.is_empty() {
            return;
        }
        let i = o.iter().position(|&x| x == self.active).unwrap_or(0) as isize;
        let n = o[((i + step).rem_euclid(o.len() as isize)) as usize];
        self.select(n, window, cx);
    }

    fn detach(&mut self, id: u64, at: Option<Bounds<Pixels>>) {
        let Some(wi) = self.session(id).and_then(|s| self.ws_idx(s.ws)) else { return };
        let rect = self.pane_rects.iter().find(|p| p.0 == id).map(|p| p.1);
        let w = &mut self.workspaces[wi];
        if w.floats.iter().any(|f| f.id == id) {
            return;
        }
        w.layout = w.layout.take().and_then(|l| l.remove(id));
        if w.zoom == Some(id) {
            w.zoom = None;
        }
        let c = self.content;
        let page = self.session(id).is_some_and(|s| matches!(s.kind, Kind::Web(_)));
        let big = self.web_big();
        let w = &mut self.workspaces[wi];
        let b = at.or(page.then_some(big)).unwrap_or_else(|| {
            let (fw, fh) = ((f32::from(c.size.width) * 0.5).clamp(320.0, 560.0), (f32::from(c.size.height) * 0.45).clamp(200.0, 340.0));
            let base = rect.map(|r| r.center()).unwrap_or(c.center());
            Bounds::new(point(base.x - px(fw / 2.0), base.y - px(fh / 2.0)), gpui::size(px(fw), px(fh)))
        });
        w.floats.push(Float { id, b, minimized: false, tiled: false });
    }

    fn dock_back(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.session(id).and_then(|s| self.ws_idx(s.ws)) else { return };
        self.workspaces[wi].floats.retain(|f| f.id != id);
        let prev = self.active;
        // Next to the last pane you used in the grid.
        let anchor = self.pane_rects.iter().find(|p| p.0 == prev).map(|p| p.0).or_else(|| self.pane_rects.last().map(|p| p.0));
        if let Some(a) = anchor {
            self.active = a;
        }
        self.place(id, None, window, cx);
    }

    fn board_on(&self) -> bool {
        self.cur_ws().is_some_and(|w| self.workspaces[w].board.on)
    }

    /// Canvas on: every pane of the grid becomes a card, the leader on top and the team in a
    /// row under it (first time: lines from the leader to each). Again: back to the grid.
    fn toggle_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        if self.workspaces[wi].browse.is_some() {
            return;
        }
        if self.workspaces[wi].board.on {
            // Back to the normal size first: the grid and the spots kept are at 100%.
            let c = self.content.center();
            let k = self.workspaces[wi].board.k();
            self.board_zoom(c, 1.0 / k, cx);
            self.workspaces[wi].board.menu = None;
            self.workspaces[wi].board.ask_at = None;
            let alive: Vec<u64> = self.sessions.iter().map(|s| s.id).collect();
            let w = &mut self.workspaces[wi];
            let mut back = w.board.saved.take();
            let mut had = vec![];
            if let Some(l) = &back {
                l.leaves(&mut had);
            }
            for id in &had {
                if !alive.contains(id) {
                    back = back.and_then(|l| l.remove(*id));
                }
            }
            had.retain(|id| alive.contains(id));
            w.board.spots = w.floats.iter().filter(|f| had.contains(&f.id)).map(|f| (f.id, f.b)).collect();
            w.floats.retain(|f| !had.contains(&f.id));
            // What was minimized before the canvas goes back to being minimized.
            for (id, tiled) in std::mem::take(&mut w.board.was_min) {
                if let Some(f) = w.floats.iter_mut().find(|f| f.id == id) {
                    f.minimized = true;
                    f.tiled = tiled;
                }
            }
            w.layout = back;
            w.board.on = false;
            w.board.linking = None;
            self.board_scales(cx);
            let a = self.active;
            self.select(a, window, cx);
            return cx.notify();
        }
        let mut ids = vec![];
        if let Some(l) = &self.workspaces[wi].layout {
            l.leaves(&mut ids);
        }
        // Minimized panes (and the ones hidden by focus mode) are cards too, and the
        // floating ones join the hierarchy: everything in the workspace is on the board.
        let w = &mut self.workspaces[wi];
        w.board.was_min = w.floats.iter().filter(|f| f.minimized).map(|f| (f.id, f.tiled)).collect();
        for f in w.floats.iter_mut() {
            f.minimized = false;
            f.tiled = false;
            if !ids.contains(&f.id) {
                ids.push(f.id);
            }
        }
        let leader = ids.iter().copied().find(|&i| {
            self.session(i).and_then(|s| s.name.as_ref()).is_some_and(|n| {
                let n = n.to_lowercase();
                n.contains("lider") || n.contains("líder") || n.contains("leader")
            })
        });
        let c = self.content;
        let (cw, ch, gap) = (460.0_f32, 290.0_f32, 36.0_f32);
        let top = c.origin.y + px(24.);
        let mid = c.origin.x + c.size.width / 2.0;
        let mut team: Vec<u64> = ids.iter().copied().filter(|&i| Some(i) != leader).collect();
        team.sort();
        let n = team.len() as f32;
        let row = n * cw + (n - 1.0).max(0.0) * gap;
        let mut spots = vec![];
        if let Some(l) = leader {
            spots.push((l, Bounds::new(point(mid - px(cw / 2.), top), gpui::size(px(cw), px(ch)))));
        }
        let y = if leader.is_some() { top + px(ch + 110.) } else { top };
        for (k, &id) in team.iter().enumerate() {
            let x = mid - px(row / 2.) + px(k as f32 * (cw + gap));
            spots.push((id, Bounds::new(point(x, y), gpui::size(px(cw), px(ch)))));
        }
        let w = &mut self.workspaces[wi];
        w.board.saved = w.layout.take();
        w.zoom = None;
        w.board.on = true;
        for (id, b) in spots {
            let b = w.board.spots.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or(b);
            w.floats.retain(|f| f.id != id);
            w.floats.push(Float { id, b, minimized: false, tiled: false });
        }
        // Someone without a spot from last time: the whole board is organized again.
        let fresh = ids.iter().any(|i| !w.board.spots.iter().any(|s| s.0 == *i));
        if let Some(l) = leader {
            // The leader leads whoever has no one above them yet.
            for &t in &team {
                if !w.board.links.iter().any(|x| x.1 == t && x.0 < ITEM_BASE) {
                    w.board.links.push((l, t));
                }
            }
        }
        self.board_scales(cx);
        self.board_channels();
        // First time: organized as a hierarchy (who opened whom, top to bottom).
        if fresh && self.workspaces[wi].board.links.iter().any(|l| l.0 < ITEM_BASE && l.1 < ITEM_BASE) {
            self.board_arrange(cx);
        } else {
            let c = self.content;
            let out = self.workspaces[wi].floats.iter().any(|f| !f.minimized && (f.b.origin.x < c.origin.x || f.b.origin.y < c.origin.y || f.b.origin.x + f.b.size.width > c.origin.x + c.size.width || f.b.origin.y + f.b.size.height > c.origin.y + c.size.height));
            if out {
                self.board_fit(cx);
            }
        }
        // The one you were on stays in front.
        let a = self.active;
        self.select(a, window, cx);
        cx.notify();
    }

    /// Drag the board (or scroll it): every card moves together.
    fn pan(&mut self, d: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        let w = &mut self.workspaces[wi];
        for f in w.floats.iter_mut() {
            f.b.origin = f.b.origin + d;
        }
        for it in w.board.items.iter_mut() {
            it.b.origin = it.b.origin + d;
        }
        w.board.pan = w.board.pan + d;
        cx.notify();
    }

    /// A pane from anywhere (another workspace, the grid) becomes a card on this board.
    fn board_bring(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cur) = self.cur_ws().map(|w| self.workspaces[w].id) else { return };
        let Some(old) = self.session(id).map(|s| s.ws) else { return };
        if old == cur && self.workspaces.iter().any(|w| w.id == cur && w.floats.iter().any(|f| f.id == id && !f.minimized)) {
            return;
        }
        if let Some(wi) = self.ws_idx(old) {
            let w = &mut self.workspaces[wi];
            w.layout = w.layout.take().and_then(|l| l.remove(id));
            w.floats.retain(|f| f.id != id);
            if w.zoom == Some(id) {
                w.zoom = None;
            }
            if w.order().is_empty() && w.id != cur {
                self.workspaces.remove(wi);
            }
        }
        let Some(wi) = self.ws_idx(cur) else { return };
        if let Some(i) = self.idx(id) {
            self.sessions[i].ws = cur;
        }
        let b = self.board_spot(wi, id);
        self.workspaces[wi].floats.push(Float { id, b, minimized: false, tiled: false });
        let k = self.workspaces[wi].board.k();
        if let Some(v) = self.session(id).and_then(|s| s.term()) {
            v.update(cx, |v, _| v.set_scale(k));
        }
        let _ = window;
        cx.notify();
    }

    fn board_rect(&self, wi: usize, id: u64) -> Option<Bounds<Pixels>> {
        let w = &self.workspaces[wi];
        w.floats.iter().find(|f| f.id == id && !f.minimized).map(|f| f.b).or_else(|| w.board.items.iter().find(|i| i.id == id && w.board.shows(&i.kind)).map(|i| i.b))
    }

    fn toggle_link(&mut self, a: u64, b: u64, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        let bd = &mut self.workspaces[wi].board;
        bd.linking = None;
        if a != b {
            let had = bd.links.len();
            bd.links.retain(|l| *l != (a, b) && *l != (b, a));
            if bd.links.len() == had {
                bd.links.push((a, b));
            }
        }
        cx.notify();
    }

    /// A note, picture or video on the board: under `near` (and linked to it), or at `at`.
    fn board_add(&mut self, kind: CKind, near: Option<u64>, at: Option<Point<Pixels>>, cx: &mut Context<Self>) -> Option<u64> {
        let wi = self.cur_ws()?;
        let (iw, ih) = match &kind {
            CKind::Note(t) => (260.0, (70.0 + (t.chars().count() as f32 / 30.0).ceil() * 19.0).min(260.0)),
            CKind::Image(_) => (300.0, 220.0),
            CKind::Video(..) => (300.0, 190.0),
            CKind::Frame(..) => (560.0, 380.0),
            CKind::Channel(_) => (240.0, 120.0),
        };
        let k = self.workspaces[wi].board.k();
        let (iw, ih) = (iw * k, ih * k);
        let owner = near.filter(|&p| self.board_rect(wi, p).is_some() && p < ITEM_BASE);
        let c = self.content;
        let origin = match (at, owner.and_then(|p| self.board_rect(wi, p).map(|r| (p, r)))) {
            (Some(p), _) => p - point(px(iw / 2.), px(ih / 2.)),
            (None, Some((p, r))) => {
                let w = &self.workspaces[wi];
                // Under its pane, one beside the other.
                let mine: Vec<Bounds<Pixels>> = w.board.links.iter().filter(|l| l.0 == p && l.1 >= ITEM_BASE).filter_map(|l| w.board.items.iter().find(|i| i.id == l.1).map(|i| i.b)).collect();
                let below = r.origin.y + r.size.height + px(60.);
                let x = mine.iter().map(|b| b.origin.x + b.size.width + px(16.)).fold(r.origin.x, |m, x| if x > m { x } else { m });
                point(x, below)
            }
            _ => point(c.center().x - px(iw / 2.), c.center().y - px(ih / 2.)),
        };
        // Never on top of another card or file: step right (then down) to the first free spot.
        let origin = if matches!(kind, CKind::Frame(..)) {
            origin
        } else {
            let w = &self.workspaces[wi];
            let taken: Vec<Bounds<Pixels>> = w.floats.iter().filter(|f| !f.minimized).map(|f| f.b).chain(w.board.items.iter().filter(|i| !matches!(i.kind, CKind::Frame(..))).map(|i| i.b)).collect();
            let mut o = origin;
            for n in 0..40 {
                let b = Bounds::new(o, gpui::size(px(iw), px(ih)));
                let Some(hit) = taken.iter().find(|t| t.intersects(&b)) else { break };
                o.x = hit.origin.x + hit.size.width + px(16.);
                if n % 8 == 7 {
                    o = point(origin.x, o.y + px(ih + 16.));
                }
            }
            o
        };
        let bd = &mut self.workspaces[wi].board;
        let id = ITEM_BASE + bd.next;
        bd.next += 1;
        bd.items.push(CItem { id, b: Bounds::new(origin, gpui::size(px(iw), px(ih))), kind });
        if let Some(p) = owner {
            bd.links.push((p, id));
        }
        cx.notify();
        Some(id)
    }

    fn board_remove(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(wi) = self.cur_ws() {
            let bd = &mut self.workspaces[wi].board;
            bd.items.retain(|i| i.id != id);
            bd.links.retain(|l| l.0 != id && l.1 != id);
        }
        cx.notify();
    }

    /// Saves the problem written in the bug panel, with where you were when you wrote it.
    fn issue_save(&mut self, cx: &mut Context<Self>) {
        let text = self.issue_buf.trim().to_string();
        if text.is_empty() {
            return;
        }
        let pane = self.session(self.active).map(|s| s.title(cx).to_string()).unwrap_or_default();
        let canvas = if self.board_on() { "canvas" } else { "grade" };
        let mut all = issues::load();
        all.push(issues::Issue { at: crate::team::now_secs(), text, place: format!("{canvas} · pane {} \"{pane}\"", self.active), done: false });
        issues::save(&all);
        self.issue_buf.clear();
    }

    /// Where a new card goes. Asked for by an agent (`velvet new`): under it, in a row with
    /// its other children (a hierarchy, top to bottom), cabled to it. From the right-click
    /// menu: where you clicked. Else beside the card you're on.
    fn board_spot(&mut self, wi: usize, id: u64) -> Bounds<Pixels> {
        let k = self.workspaces[wi].board.k();
        let size = gpui::size(px(460. * k), px(290. * k));
        if let Some(at) = self.workspaces[wi].board.ask_at.take() {
            return Bounds::new(at, size);
        }
        let c = self.content;
        if let Some(p) = self.board_parent.take().filter(|&p| p != id) {
            if let Some(r) = self.board_rect(wi, p) {
                let w = &mut self.workspaces[wi];
                if !w.board.links.iter().any(|l| *l == (p, id) || *l == (id, p)) {
                    w.board.links.push((p, id));
                }
                let kids: Vec<Bounds<Pixels>> = w.board.links.iter().filter(|l| l.0 == p && l.1 != id && l.1 < ITEM_BASE).filter_map(|l| w.floats.iter().find(|f| f.id == l.1).map(|f| f.b)).collect();
                let y = r.origin.y + r.size.height + px(110. * k);
                let x = kids.iter().filter(|b| b.origin.y >= y - px(40.)).map(|b| b.origin.x + b.size.width + px(36. * k)).fold(None::<Pixels>, |m, x| Some(m.map_or(x, |m| if x > m { x } else { m })));
                let x = x.unwrap_or(r.origin.x);
                return Bounds::new(point(x, y), size);
            }
        }
        let near = self.workspaces[wi].floats.iter().find(|f| f.id == self.active).map(|f| f.b);
        match near {
            Some(r) => Bounds::new(point(r.origin.x + r.size.width + px(40. * k), r.origin.y), r.size),
            None => Bounds::new(point(c.center().x - size.width / 2.0, c.center().y - size.height / 2.0), size),
        }
    }

    /// Zoom the board by `f` around `at`: every card, item and line moves and grows with it,
    /// and the terminals draw their text at the new size (same columns and rows).
    fn board_zoom(&mut self, at: Point<Pixels>, f: f32, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        let old = self.workspaces[wi].board.k();
        let new = (old * f).clamp(0.25, 2.0);
        let f = new / old;
        if (f - 1.0).abs() < 0.0001 {
            return;
        }
        let sc = |p: Point<Pixels>| point(at.x + (p.x - at.x) * f, at.y + (p.y - at.y) * f);
        let w = &mut self.workspaces[wi];
        for fl in w.floats.iter_mut() {
            fl.b = Bounds::new(sc(fl.b.origin), gpui::size(fl.b.size.width * f, fl.b.size.height * f));
        }
        for it in w.board.items.iter_mut() {
            it.b = Bounds::new(sc(it.b.origin), gpui::size(it.b.size.width * f, it.b.size.height * f));
        }
        for st in w.board.strokes.iter_mut() {
            for p in st.pts.iter_mut() {
                *p = sc(*p);
            }
        }
        w.board.pan = sc(w.board.pan);
        w.board.scale = new;
        self.board_scales(cx);
        cx.notify();
    }

    /// Every terminal on this board draws at the board's zoom (and back to 1 off it).
    fn board_scales(&mut self, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        let (on, k) = (self.workspaces[wi].board.on, self.workspaces[wi].board.k());
        let ids: Vec<u64> = self.workspaces[wi].floats.iter().map(|f| f.id).collect();
        for s in &self.sessions {
            if !ids.contains(&s.id) && s.ws == self.workspaces[wi].id && on {
                continue;
            }
            if let Some(v) = s.term() {
                let want = if on && ids.contains(&s.id) { k } else { 1.0 };
                v.update(cx, |v, cx| {
                    if v.set_scale(want) {
                        cx.notify();
                    }
                });
            }
        }
    }

    /// The eraser at `p`: every drawn line passing within a few points of it goes.
    fn board_erase(&mut self, p: Point<Pixels>) {
        let Some(wi) = self.cur_ws() else { return };
        let r = 14.0;
        let (px_, py_) = (f32::from(p.x), f32::from(p.y));
        // Distance to each piece of the line, not just its points (a fast stroke has few).
        let hit = |st: &Ink| {
            let st = &st.pts;
            if st.len() == 1 {
                let (dx, dy) = (f32::from(st[0].x) - px_, f32::from(st[0].y) - py_);
                return dx * dx + dy * dy < r * r;
            }
            st.windows(2).any(|w| {
                let (ax, ay, bx, by) = (f32::from(w[0].x), f32::from(w[0].y), f32::from(w[1].x), f32::from(w[1].y));
                let (vx, vy) = (bx - ax, by - ay);
                let len = vx * vx + vy * vy;
                let t = if len > 0.0 { (((px_ - ax) * vx + (py_ - ay) * vy) / len).clamp(0.0, 1.0) } else { 0.0 };
                let (dx, dy) = (ax + vx * t - px_, ay + vy * t - py_);
                dx * dx + dy * dy < r * r
            })
        };
        let bd = &mut self.workspaces[wi].board;
        bd.strokes.retain(|st| !hit(st));
    }

    /// Everything on the board, fitted in the window.
    fn board_fit(&mut self, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        let w = &self.workspaces[wi];
        let rects: Vec<Bounds<Pixels>> = w.floats.iter().filter(|f| !f.minimized).map(|f| f.b).chain(w.board.items.iter().filter(|i| w.board.shows(&i.kind)).map(|i| i.b)).collect();
        let Some(first) = rects.first().copied() else { return };
        let all = rects.iter().fold(first, |a, b| a.union(b));
        let c = self.content;
        let pad = 48.0;
        let fx = (f32::from(c.size.width) - pad * 2.0) / f32::from(all.size.width).max(1.0);
        let fy = (f32::from(c.size.height) - pad * 2.0 - 56.0) / f32::from(all.size.height).max(1.0);
        let f = fx.min(fy);
        let old = w.board.k();
        let f = (old * f).clamp(0.25, 1.0) / old;
        self.board_zoom(all.origin, f, cx);
        let w = &self.workspaces[wi];
        let rects: Vec<Bounds<Pixels>> = w.floats.iter().filter(|f| !f.minimized).map(|f| f.b).chain(w.board.items.iter().filter(|i| w.board.shows(&i.kind)).map(|i| i.b)).collect();
        let all = rects.iter().fold(rects[0], |a, b| a.union(b));
        let target = point(c.center().x, c.center().y - px(20.));
        let d = target - all.center();
        self.pan(d, cx);
    }

    /// Organize as a hierarchy: whoever has no one above (the leader first) on top, the ones
    /// they opened in a row under them, and so on down; each channel beside its first member.
    fn board_arrange(&mut self, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        let k = self.workspaces[wi].board.k();
        let (cw, ch, gx, gy) = (460.0 * k, 290.0 * k, 36.0 * k, 110.0 * k);
        let cards: Vec<u64> = self.workspaces[wi].floats.iter().filter(|f| !f.minimized).map(|f| f.id).collect();
        let links = self.workspaces[wi].board.links.clone();
        let is_leader = |this: &Self, i: u64| this.session(i).and_then(|s| s.name.as_ref()).is_some_and(|n| {
            let n = n.to_lowercase();
            n.contains("lider") || n.contains("líder") || n.contains("leader")
        });
        // Parent: the first card cabled to it from above (link a→b = a opened / leads b).
        let parent = |i: u64| links.iter().find(|l| l.1 == i && l.0 < ITEM_BASE && cards.contains(&l.0) && l.0 != i).map(|l| l.0);
        let mut roots: Vec<u64> = cards.iter().copied().filter(|&i| parent(i).is_none() || is_leader(self, i)).collect();
        roots.sort_by_key(|&i| (!is_leader(self, i), i));
        let mut level: Vec<Vec<u64>> = vec![];
        let mut seen: Vec<u64> = vec![];
        let mut cur = roots.clone();
        while !cur.is_empty() && level.len() < 12 {
            cur.retain(|i| !seen.contains(i));
            if cur.is_empty() {
                break;
            }
            seen.extend(cur.iter().copied());
            let next: Vec<u64> = cur
                .iter()
                .flat_map(|&p| {
                    let mut kids: Vec<u64> = cards.iter().copied().filter(|&c| parent(c) == Some(p)).collect();
                    kids.sort();
                    kids
                })
                .filter(|c| !seen.contains(c))
                .collect();
            level.push(std::mem::replace(&mut cur, next));
        }
        for &c in &cards {
            if !seen.contains(&c) {
                level.last_mut().map(|l| l.push(c));
            }
        }
        // What each part of the pipeline holds now (by center), to wrap it again after.
        let frame_of: Vec<(u64, Vec<u64>)> = {
            let w = &self.workspaces[wi];
            let things: Vec<(u64, Bounds<Pixels>)> = w.floats.iter().filter(|f| !f.minimized).map(|f| (f.id, f.b)).chain(w.board.items.iter().filter(|i| !matches!(i.kind, CKind::Frame(..) | CKind::Channel(_))).map(|i| (i.id, i.b))).collect();
            w.board.items.iter().filter(|i| matches!(i.kind, CKind::Frame(..))).map(|fr| (fr.id, things.iter().filter(|t| fr.b.contains(&t.1.center())).map(|t| t.0).collect())).collect()
        };
        // Notes, pictures and videos: under the card they belong to (cabled from it), the rest in a row at the end.
        let owned = |id: u64| links.iter().find(|l| l.1 == id && l.0 < ITEM_BASE && cards.contains(&l.0)).map(|l| l.0);
        let files: Vec<(u64, f32, Option<u64>)> = self.workspaces[wi]
            .board
            .items
            .iter()
            .filter(|i| matches!(i.kind, CKind::Note(_) | CKind::Image(_) | CKind::Video(..)))
            .map(|i| (i.id, f32::from(i.b.size.height) / f32::from(i.b.size.width).max(1.0), owned(i.id)))
            .collect();
        let gi = 16.0 * k;
        // The block of files under one card: one takes the card's width, more go two by two.
        let block = |card: u64| -> Vec<(u64, f32, f32, f32, f32)> {
            let mine: Vec<&(u64, f32, Option<u64>)> = files.iter().filter(|f| f.2 == Some(card)).collect();
            let cols = if mine.len() <= 1 { 1 } else { 2 };
            let colw = (cw - gi * (cols as f32 - 1.0)) / cols as f32;
            let mut out = vec![];
            let mut y = 0.0;
            for row in mine.chunks(cols) {
                let rh = row.iter().map(|f| colw * f.1).fold(0.0, f32::max);
                for (j, f) in row.iter().enumerate() {
                    out.push((f.0, j as f32 * (colw + gi), y, colw, colw * f.1));
                }
                y += rh + gi;
            }
            out
        };
        let block_h = |card: u64| block(card).iter().map(|b| b.2 + b.4).fold(0.0, f32::max);
        let c = self.content;
        let mid = f32::from(c.origin.x + c.size.width / 2.0);
        let top = f32::from(c.origin.y) + 40.0;
        let mut spots: Vec<(u64, Bounds<Pixels>)> = vec![];
        let mut fspots: Vec<(u64, Bounds<Pixels>)> = vec![];
        let mut y = top;
        for row in level.iter() {
            let n = row.len() as f32;
            let width = n * cw + (n - 1.0).max(0.0) * gx;
            let extra = row.iter().map(|&i| block_h(i)).fold(0.0, f32::max);
            for (j, &id) in row.iter().enumerate() {
                let x = mid - width / 2.0 + j as f32 * (cw + gx);
                spots.push((id, Bounds::new(point(px(x), px(y)), gpui::size(px(cw), px(ch)))));
                for (fid, dx, dy, fw, fh) in block(id) {
                    fspots.push((fid, Bounds::new(point(px(x + dx), px(y + ch + gi + dy)), gpui::size(px(fw), px(fh)))));
                }
            }
            y += ch + if extra > 0.0 { extra + gi * 2.0 } else { 0.0 } + gy;
        }
        // Loose files: a row (four at most) under everything.
        let loose: Vec<&(u64, f32, Option<u64>)> = files.iter().filter(|f| f.2.is_none()).collect();
        let lw = 340.0 * k;
        for row in loose.chunks(4) {
            let n = row.len() as f32;
            let width = n * lw + (n - 1.0) * gx;
            let rh = row.iter().map(|f| lw * f.1).fold(0.0, f32::max);
            for (j, f) in row.iter().enumerate() {
                fspots.push((f.0, Bounds::new(point(px(mid - width / 2.0 + j as f32 * (lw + gx)), px(y)), gpui::size(px(lw), px(lw * f.1)))));
            }
            y += rh + gy;
        }
        let w = &mut self.workspaces[wi];
        for (id, b) in &spots {
            if let Some(f) = w.floats.iter_mut().find(|f| f.id == *id) {
                f.b = *b;
            }
        }
        for (id, b) in &fspots {
            if let Some(it) = w.board.items.iter_mut().find(|i| i.id == *id) {
                it.b = *b;
            }
        }
        // Parts of the pipeline wrap what they held; an empty one waits under everything.
        let all: Vec<(u64, Bounds<Pixels>)> = spots.iter().chain(fspots.iter()).copied().collect();
        let pad = px(28. * k);
        let mut ex = px(mid - 280. * k);
        for (fid, members) in &frame_of {
            let rs: Vec<Bounds<Pixels>> = all.iter().filter(|a| members.contains(&a.0)).map(|a| a.1).collect();
            let Some(it) = w.board.items.iter_mut().find(|i| i.id == *fid) else { continue };
            if let Some(first) = rs.first().copied() {
                let u = rs.iter().fold(first, |a, b| a.union(b));
                it.b = Bounds::new(point(u.origin.x - pad, u.origin.y - pad - px(12.)), gpui::size(u.size.width + pad * 2.0, u.size.height + pad * 2.0 + px(12.)));
            } else {
                it.b.origin = point(ex, px(y));
                ex += it.b.size.width + px(gx);
            }
        }
        // Channels: to the right of the top row.
        let right = spots.iter().filter(|s| s.1.origin.y <= px(top + 1.0)).map(|s| s.1.origin.x + s.1.size.width).fold(px(mid), |m, x| if x > m { x } else { m });
        let mut y = px(top);
        for it in w.board.items.iter_mut().filter(|i| matches!(i.kind, CKind::Channel(_))) {
            it.b.origin = point(right + px(60. * k), y);
            y += it.b.size.height + px(24. * k);
        }
        // Free-hand lines don't belong to anything: organizing cleans them off.
        w.board.strokes.clear();
        w.board.pen = false;
        w.board.eraser = false;
        self.board_fit(cx);
    }

    /// Each channel that has someone on this board gets its node, beside its first member.
    fn board_channels(&mut self) {
        let Some(wi) = self.cur_ws() else { return };
        if !self.workspaces[wi].board.on {
            return;
        }
        let here: Vec<u64> = self.workspaces[wi].floats.iter().map(|f| f.id).collect();
        let groups: Vec<(String, Vec<u64>)> = self.team.lock().map(|r| r.groups.iter().map(|g| (g.name.clone(), g.members.clone())).collect()).unwrap_or_default();
        let k = self.workspaces[wi].board.k();
        for (name, members) in &groups {
            let first = members.iter().find(|m| here.contains(m)).copied();
            let has = self.workspaces[wi].board.items.iter().any(|i| matches!(&i.kind, CKind::Channel(n) if n == name));
            match (first, has) {
                (Some(m), false) => {
                    let r = self.board_rect(wi, m).unwrap_or(self.content);
                    let bd = &mut self.workspaces[wi].board;
                    let id = ITEM_BASE + bd.next;
                    bd.next += 1;
                    let at = point(r.origin.x + r.size.width + px(60. * k), r.origin.y);
                    // Readable at any zoom: it never gets smaller than its text.
                    let kk = k.max(0.85);
                    bd.items.push(CItem { id, b: Bounds::new(at, gpui::size(px(270. * kk), px(132. * kk))), kind: CKind::Channel(name.clone()) });
                }
                (None, true) => {}
                _ => {}
            }
        }
        // A channel deleted elsewhere leaves the board too.
        self.workspaces[wi].board.items.retain(|i| match &i.kind {
            CKind::Channel(n) => groups.iter().any(|g| &g.0 == n),
            _ => true,
        });
    }

    /// The channel node's id on this board, if it has one.
    fn board_chan_id(&self, wi: usize, name: &str) -> Option<u64> {
        self.workspaces[wi].board.items.iter().find(|i| matches!(&i.kind, CKind::Channel(n) if n == name)).map(|i| i.id)
    }

    fn board_chan_name(&self, wi: usize, id: u64) -> Option<String> {
        self.workspaces[wi].board.items.iter().find(|i| i.id == id).and_then(|i| match &i.kind {
            CKind::Channel(n) => Some(n.clone()),
            _ => None,
        })
    }

    /// A cable dropped between two things. To a channel: that pane joins it (or leaves).
    /// Between two panes: they're connected (`velvet who` tells each about the other).
    fn board_cable(&mut self, a: u64, b: u64, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        if a == b {
            return;
        }
        let chan = |this: &Self, x: u64| this.board_chan_name(wi, x);
        match (chan(self, a), chan(self, b)) {
            (Some(g), None) | (None, Some(g)) => {
                let pane = if chan(self, a).is_some() { b } else { a };
                if pane >= ITEM_BASE {
                    return self.toggle_link(a, b, cx);
                }
                let member = self.team.lock().map(|r| r.groups.iter().any(|x| x.name == g && x.members.contains(&pane))).unwrap_or(false);
                if member {
                    crate::team::remove_member(&self.team, &g, pane);
                } else {
                    crate::team::add_member(&self.team, &g, pane, true);
                }
                cx.notify();
            }
            _ => {
                let new = !self.workspaces[wi].board.links.iter().any(|l| *l == (a, b) || *l == (b, a));
                self.toggle_link(a, b, cx);
                // Two agents just cabled: each one hears who's on the other end.
                if new && a < ITEM_BASE && b < ITEM_BASE {
                    for (x, y) in [(a, b), (b, a)] {
                        if self.session(x).is_some_and(|s| s.agent.is_some()) {
                            let name = self.session(y).map(|s| s.title(cx).to_string()).unwrap_or_default();
                            let role = self.session(y).and_then(|s| s.role.clone()).map(|r| format!(" (papel: {r})")).unwrap_or_default();
                            self.role_say.push((x, format!("[canvas do Velvet] Você agora está conectado por cabo com o pane {y} \"{name}\"{role}. Vocês podem se falar com: velvet send {y} \"mensagem\"")));
                        }
                    }
                }
            }
        }
    }

    /// Opens a new agent with its role already in its head (canvas › Novo agente).
    fn board_new_agent(&mut self, role: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ai) = AGENTS.iter().position(|a| a.cmd == "claude") else { return };
        let prompt = (!role.is_empty()).then(|| {
            format!("Seu papel neste time (definido por quem usa este Velvet, no canvas do Velvet): {role}. Rode `velvet who` pra ver os outros panes e com quem você está conectado por cabo. Se apresente em uma linha e espere a primeira tarefa.")
        });
        if let Some(id) = self.launch_agent_with(ai, None, prompt, window, cx) {
            if let Some(i) = self.idx(id) {
                self.sessions[i].role = (!role.is_empty()).then_some(role);
            }
        }
        cx.notify();
    }

    fn minimize(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.session(id).and_then(|s| self.ws_idx(s.ws)) else { return };
        // A pane in the grid leaves it (the others take its room) and waits as a pill.
        let tiled = self.workspaces[wi].layout.as_ref().is_some_and(|l| l.contains(id)) && self.workspaces[wi].browse.is_none();
        if tiled {
            // Never empty the grid: the last pane stays.
            let mut ids = vec![];
            if let Some(l) = &self.workspaces[wi].layout {
                l.leaves(&mut ids);
            }
            if ids.len() < 2 {
                return;
            }
            self.detach(id, None);
        }
        if let Some(f) = self.workspaces[wi].floats.iter_mut().find(|f| f.id == id) {
            f.minimized = true;
            f.tiled |= tiled;
        }
        self.pane_rects.retain(|p| p.0 != id);
        if let Some(next) = self.pane_rects.last().map(|p| p.0) {
            self.select(next, window, cx);
        }
        cx.notify();
    }

    /// A pill clicked: a pane minimized out of the grid goes back into it, a float just opens.
    fn restore(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let tiled = self.session(id).and_then(|s| self.ws_idx(s.ws)).is_some_and(|wi| self.workspaces[wi].floats.iter().any(|f| f.id == id && f.tiled));
        if tiled {
            self.dock_back(id, window, cx);
        }
        self.select(id, window, cx);
    }

    /// Focus: every other pane of the grid goes to a pill. Again and they all come back.
    fn focus_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        let back: Vec<u64> = self.workspaces[wi].floats.iter().filter(|f| f.tiled && f.minimized).map(|f| f.id).collect();
        if !back.is_empty() {
            let keep = self.active;
            for id in back {
                self.dock_back(id, window, cx);
            }
            return self.select(keep, window, cx);
        }
        let keep = self.active;
        let mut ids = vec![];
        if let Some(l) = &self.workspaces[wi].layout {
            l.leaves(&mut ids);
        }
        for id in ids.into_iter().filter(|&i| i != keep) {
            self.minimize(id, window, cx);
        }
        self.select(keep, window, cx);
    }

    /// Browser mode: the page takes the whole window and the terminals float over it in a
    /// corner (the one you were in open, the rest as pills). Again and it all goes back.
    fn toggle_browse(&mut self, web: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.session(web).and_then(|s| self.ws_idx(s.ws)) else { return };
        if self.workspaces[wi].browse.is_some() {
            let back = self.browse_back(wi);
            let w = &mut self.workspaces[wi];
            let (_, _, floated) = w.browse.take().unwrap();
            let mut had = vec![];
            if let Some(l) = &back {
                l.leaves(&mut had);
            }
            // The ones it floated go home.
            w.floats.retain(|f| !(floated.contains(&f.id) && had.contains(&f.id)));
            w.layout = back;
            w.zoom = None;
            let a = self.active;
            if self.session(a).is_some_and(|s| s.term().is_some()) {
                self.select(a, window, cx);
            }
            return cx.notify();
        }
        let b = self.browse_card();
        let Some(saved) = self.workspaces[wi].layout.clone() else { return };
        let mut ids = vec![];
        saved.leaves(&mut ids);
        if !ids.contains(&web) {
            return;
        }
        // Other pages become tabs (hidden until picked); everything else floats.
        let others: Vec<u64> = ids.into_iter().filter(|&i| i != web && !self.session(i).is_some_and(|s| matches!(s.kind, Kind::Web(_)))).collect();
        let w = &mut self.workspaces[wi];
        let open = if others.contains(&self.active) { Some(self.active) } else { others.first().copied() };
        w.layout = Some(Node::Leaf(web));
        w.zoom = None;
        for &id in &others {
            w.floats.retain(|f| f.id != id);
            w.floats.push(Float { id, b, minimized: Some(id) != open, tiled: false });
        }
        // The open one on top.
        if let Some(o) = open {
            if let Some(i) = w.floats.iter().position(|f| f.id == o) {
                let f = w.floats.remove(i);
                w.floats.push(f);
            }
        }
        w.browse = Some((web, saved, others));
        match open {
            Some(o) => self.select(o, window, cx),
            None => self.select(web, window, cx),
        }
        cx.notify();
    }

    /// The layout browser mode goes back to: the old one, minus panes closed meanwhile,
    /// plus panes opened during the mode (next to the page).
    fn browse_back(&self, wi: usize) -> Option<Node> {
        let w = &self.workspaces[wi];
        let (web, saved, _) = w.browse.as_ref()?;
        let mut back = Some(saved.clone());
        let mut had = vec![];
        saved.leaves(&mut had);
        for id in &had {
            if self.session(*id).is_none() {
                back = back.and_then(|l| l.remove(*id));
            }
        }
        let mut now = vec![];
        if let Some(l) = &w.layout {
            l.leaves(&mut now);
        }
        for t in self.browse_tabs(wi) {
            if !now.contains(&t) {
                now.push(t);
            }
        }
        for id in now {
            if !had.contains(&id) {
                match &mut back {
                    Some(l) => {
                        let mut v = vec![];
                        l.leaves(&mut v);
                        let t = if v.contains(web) { *web } else { *v.last().unwrap() };
                        l.split(t, id, Dir::Row, true);
                    }
                    None => back = Some(Node::Leaf(id)),
                }
            }
        }
        back
    }

    fn browsing(&self, web: u64) -> bool {
        self.session(web).and_then(|s| self.ws_idx(s.ws)).is_some_and(|wi| self.workspaces[wi].browse.as_ref().is_some_and(|b| b.0 == web))
    }

    /// Is `id`'s workspace in browser mode?
    fn browsing_ws_of(&self, id: u64) -> bool {
        self.session(id).and_then(|s| self.ws_idx(s.ws)).is_some_and(|wi| self.workspaces[wi].browse.is_some())
    }

    /// Browser mode's tabs: every page of the workspace that isn't floating.
    fn browse_tabs(&self, wi: usize) -> Vec<u64> {
        let w = &self.workspaces[wi];
        self.sessions.iter().filter(|s| s.ws == w.id && matches!(s.kind, Kind::Web(_)) && !w.floats.iter().any(|f| f.id == s.id)).map(|s| s.id).collect()
    }

    /// Browser mode: shows tab `id` (the others stay loaded, hidden).
    fn browse_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.session(id).and_then(|s| self.ws_idx(s.ws)) else { return };
        let w = &mut self.workspaces[wi];
        let Some(b) = w.browse.as_mut() else { return };
        b.0 = id;
        w.layout = Some(Node::Leaf(id));
        w.zoom = None;
        self.select(id, window, cx);
        cx.notify();
    }

    /// The page the top bar's address belongs to: the active pane if it's a browser, else
    /// browser mode's page (there a terminal card may hold the keys, the page owns the window).
    /// A browser pane with nothing on top of the page: tabs on top put its address, arrows and
    /// reload in the toolbar, so the page takes the whole pane (the canvas keeps the header).
    /// Only browser mode's page goes bare: a page in the grid keeps its header (the Mac's lights
    /// and a handle to drag it anywhere), even with the tabs up in the toolbar.
    fn web_bare(&self, id: u64) -> bool {
        self.config.tabs_top && !self.board_on() && self.browsing(id) && self.session(id).is_some_and(|s| matches!(s.kind, Kind::Web(_)))
    }

    /// A page in the grid with the tabs on top: no header row, its buttons float in a little
    /// pill over the page's top-right corner (cut out of the page, or the native view hides it).
    fn web_pill(&self, id: u64) -> bool {
        self.config.tabs_top && !self.board_on() && !self.browsing(id) && self.session(id).is_some_and(|s| matches!(s.kind, Kind::Web(_)))
    }

    fn is_float(&self, id: u64) -> bool {
        self.cur_ws().is_some_and(|w| self.workspaces[w].floats.iter().any(|f| f.id == id && !f.minimized))
    }

    /// Where `id`'s page is on screen right now (a floating one first: it's on top).
    fn page_rect(&self, id: u64) -> Option<Bounds<Pixels>> {
        let w = self.cur_ws()?;
        self.workspaces[w].floats.iter().find(|f| f.id == id && !f.minimized).map(|f| f.b).or_else(|| self.pane_rects.iter().find(|p| p.0 == id).map(|p| p.1))
    }

    /// The glass pill over `id`'s top-right corner.
    fn pill_bounds(&self, id: u64) -> Option<Bounds<Pixels>> {
        let r = self.page_rect(id)?;
        let pw = if self.is_float(id) { PILL_W - 36. } else { PILL_W };
        let room = (f32::from(r.size.width) - 2. * PILL_IN - pw).max(0.);
        let k = self.pill_x.get(&id).copied().unwrap_or(1.0).clamp(0.0, 1.0);
        Some(Bounds::new(point(r.origin.x + px(PILL_IN + room * k), r.origin.y + px(PILL_IN)), gpui::size(px(pw), px(PILL_HH))))
    }

    /// Every ~40 ms: the pill shows when the mouse comes to the top of a page, and goes
    /// away a moment after it leaves (so it never sits over what you're reading).
    fn pill_tick(&mut self, cx: &mut Context<Self>) {
        if self.pill_grab || self.pill_slide {
            return;
        }
        let m = crate::glass::mouse_in_main().map(|(x, y)| point(px(x), px(y)));
        let busy = self.drag.is_some() || self.menu != Menu::None || self.preview.is_some();
        // A page seen for the first time shows its pill for a moment, so you know it's there.
        let fresh = self.pane_rects.iter().map(|p| p.0).chain(self.cur_ws().into_iter().flat_map(|w| self.workspaces[w].floats.iter().map(|f| f.id)).collect::<Vec<_>>()).find(|&id| self.web_pill(id) && !self.pill_seen.contains(&id));
        if let Some(id) = fresh {
            self.pill_seen.insert(id);
            self.pill_intro = Some((id, Instant::now()));
        }
        let intro = self.pill_intro.filter(|(id, t)| t.elapsed() < Duration::from_millis(PILL_INTRO_MS) && self.web_pill(*id)).map(|p| p.0);
        if intro.is_none() {
            self.pill_intro = None;
        }
        let want = m.filter(|_| !busy).and_then(|m| {
            let mut pages: Vec<u64> = vec![];
            if let Some(w) = self.cur_ws() {
                pages.extend(self.workspaces[w].floats.iter().rev().filter(|f| !f.minimized).map(|f| f.id));
            }
            pages.extend(self.pane_rects.iter().map(|p| p.0));
            // The topmost pane under the mouse; only right where its pill lives calls it.
            let top = pages.into_iter().find(|&id| self.page_rect(id).is_some_and(|r| r.contains(&m)))?;
            let pb = self.pill_bounds(top).filter(|_| self.web_pill(top))?;
            let reach = if self.pill_on == Some(top) { PILL_REACH + 14. } else { PILL_REACH };
            let near = Bounds::new(point(pb.origin.x - px(reach), pb.origin.y - px(PILL_IN)), gpui::size(pb.size.width + px(2. * reach), pb.size.height + px(PILL_IN + reach)));
            near.contains(&m).then_some(top)
        }).or(intro.filter(|_| !busy));
        if want.is_some() {
            self.pill_away = None;
        }
        let next = match (want, self.pill_on) {
            (Some(w), _) => Some(w),
            // Left: it lingers a little, then fades.
            (None, Some(cur)) => {
                let away = *self.pill_away.get_or_insert_with(Instant::now);
                if busy || away.elapsed() > Duration::from_millis(PILL_LINGER_MS) { None } else { Some(cur) }
            }
            (None, None) => None,
        };
        if next != self.pill_on {
            if let Some(cur) = self.pill_on {
                self.pill_last = self.pill_bounds(cur);
                self.pill_gone = Some(cur);
            }
            // Hopping straight from one page to another: no fade, it just moves.
            let hop = next.is_some() && self.pill_on.is_some() && self.pill_at.elapsed().as_secs_f32() > PILL_FADE;
            self.pill_on = next;
            if !hop {
                self.pill_at = Instant::now();
            }
            cx.notify();
        }
    }

    /// The pill's frame and how visible it is (fading in and out).
    fn pill_frame(&self) -> (Option<(Bounds<Pixels>, f32)>, bool) {
        let k = (self.pill_at.elapsed().as_secs_f32() / PILL_FADE).min(1.0);
        let e = 1.0 - (1.0 - k).powi(2);
        match self.pill_on {
            Some(id) if !self.pill_grab => (self.pill_bounds(id).map(|b| (b, if self.pill_slide { 1.0 } else { e })), k < 1.0),
            _ => (self.pill_last.filter(|_| k < 1.0 && !self.pill_grab).map(|b| (b, 1.0 - e)), k < 1.0),
        }
    }

    fn pill_action(&mut self, k: u8, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pill_on else { return };
        let floating = self.is_float(id);
        match k {
            0 => {
                let Some(m) = crate::glass::mouse_in_main() else { return };
                self.select(id, window, cx);
                self.start_pane_drag(id, point(px(m.0), px(m.1)));
                self.pill_grab = true;
                self.pill_on = None;
                // The pill's window holds the mouse: follow it from the system until let go.
                cx.spawn_in(window, async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(12)).await;
                    let go = this.update_in(cx, |this, window, cx| {
                        let m = crate::glass::mouse_in_main();
                        if !crate::glass::mouse_down() || this.drag.is_none() {
                            this.pill_grab = false;
                            this.drag_end(window, cx);
                            return false;
                        }
                        if let Some((x, y)) = m {
                            this.drag_move(point(px(x), px(y)), cx);
                        }
                        true
                    });
                    if !matches!(go, Ok(true)) {
                        break;
                    }
                })
                .detach();
            }
            5 => {
                let (Some(m), Some(r)) = (crate::glass::mouse_in_main(), self.page_rect(id)) else { return };
                let pw = if floating { PILL_W - 36. } else { PILL_W };
                let room = (f32::from(r.size.width) - 2. * PILL_IN - pw).max(1.);
                let from = self.pill_x.get(&id).copied().unwrap_or(1.0);
                self.pill_slide = true;
                // Sideways along the page's top, wherever it's out of the way.
                cx.spawn_in(window, async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(12)).await;
                    let go = this.update(cx, |this, cx| {
                        if !crate::glass::mouse_down() {
                            this.pill_slide = false;
                            this.pill_away = None;
                            cx.notify();
                            return false;
                        }
                        if let Some((x, _)) = crate::glass::mouse_in_main() {
                            this.pill_x.insert(id, (from + (x - m.0) / room).clamp(0.0, 1.0));
                            cx.notify();
                        }
                        true
                    });
                    if !matches!(go, Ok(true)) {
                        break;
                    }
                })
                .detach();
                return;
            }
            1 => self.toggle_browse(id, window, cx),
            2 => self.close(id, window, cx),
            3 => self.minimize(id, window, cx),
            _ if floating => self.dock_back(id, window, cx),
            _ => self.toggle_zoom(id, cx),
        }
        if k != 0 {
            self.pill_on = None;
            self.pill_last = None;
        }
        cx.notify();
    }

    /// The globe on a terminal's header: brings the workspace's browser right beside it (out of
    /// wherever it was, floating or tiled); no browser yet, one opens.
    fn web_beside(&mut self, term: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.session(term).and_then(|s| self.ws_idx(s.ws)) else { return };
        let ws = self.workspaces[wi].id;
        let web = self.sessions.iter().rev().find(|s| s.ws == ws && s.id != term && matches!(s.kind, Kind::Web(_))).map(|s| s.id);
        let Some(web) = web else {
            self.select(term, window, cx);
            return self.open_browser(window, cx);
        };
        let w = &mut self.workspaces[wi];
        w.floats.retain(|f| f.id != web);
        if w.zoom.is_some() {
            w.zoom = None;
        }
        let rest = w.layout.take().and_then(|l| l.remove(web));
        w.layout = match rest {
            Some(mut l) => {
                l.split(term, web, Dir::Row, true);
                Some(l)
            }
            None => Some(Node::Leaf(web)),
        };
        if !w.layout.as_ref().is_some_and(|l| l.contains(term)) {
            // The terminal was floating: it lands on the browser's left in the grid.
            w.floats.retain(|f| f.id != term);
            if let Some(l) = w.layout.as_mut() {
                l.split(web, term, Dir::Row, false);
            }
        }
        self.select(web, window, cx);
        cx.notify();
    }

    fn addr_web(&self) -> Option<u64> {
        if self.session(self.active).is_some_and(|s| matches!(s.kind, Kind::Web(_))) {
            return Some(self.active);
        }
        self.cur_ws().and_then(|i| self.workspaces[i].browse.as_ref().map(|b| b.0)).filter(|&id| self.session(id).is_some())
    }

    /// Where a browser opens: ~90% of the content area, centered.
    fn web_big(&self) -> Bounds<Pixels> {
        let c = self.content;
        let (w, h) = (f32::from(c.size.width) * 0.9, f32::from(c.size.height) * 0.9);
        Bounds::new(point(c.origin.x + (c.size.width - px(w)) / 2.0, c.origin.y + (c.size.height - px(h)) / 2.0), gpui::size(px(w), px(h)))
    }

    /// Where browser mode's terminal card floats: bottom-right, terminal-sized.
    fn browse_card(&self) -> Bounds<Pixels> {
        let c = self.content;
        let (fw, fh) = ((f32::from(c.size.width) * 0.36).clamp(360.0, 520.0), (f32::from(c.size.height) * 0.42).clamp(220.0, 360.0));
        Bounds::new(point(c.origin.x + c.size.width - px(fw + 18.), c.origin.y + c.size.height - px(fh + 18.)), gpui::size(px(fw), px(fh)))
    }

    fn toggle_zoom(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(wi) = self.session(id).and_then(|s| self.ws_idx(s.ws)) {
            let w = &mut self.workspaces[wi];
            if w.layout.as_ref().is_some_and(|l| l.contains(id)) {
                w.zoom = if w.zoom == Some(id) { None } else { Some(id) };
            }
        }
        cx.notify();
    }

    /// The top bar's address field takes the keyboard: the current page's address
    /// (selected, so typing replaces it) or empty on a terminal.
    fn start_addr_edit(&mut self, cx: &mut Context<Self>) {
        self.fresh_tab = None;
        let initial = match self.session(self.addr_web().unwrap_or(self.active)) {
            Some(Session { kind: Kind::Web(w), .. }) => {
                w.release_keys();
                let u = w.url();
                if u.starts_with("about:") { String::new() } else { u }
            }
            _ => String::new(),
        };
        self.edit_fresh = !initial.is_empty();
        self.ghost_off = false;
        self.editing = Some((ADDR_EDIT, initial, EditKind::Url));
        self.sync_web_focus();
        cx.notify();
    }

    /// Enter in the top bar: a URL/domain opens, anything else is searched on Google.
    /// The active browser loads it; otherwise a new browser pane opens beside you.
    fn addr_go(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let fresh = self.fresh_tab.take();
        if text.trim().is_empty() {
            if let Some(v) = fresh.and_then(|id| self.session(id)).and_then(|s| s.term()) {
                v.read(cx).focus(window);
            }
            return;
        }
        let before = self.active;
        self.addr_go_inner(text, window, cx);
        // What you typed opened somewhere else: the empty ⌘T terminal goes away.
        if let Some(f) = fresh {
            if self.active != f && before == f && self.session(f).is_some() {
                self.close(f, window, cx);
            }
        }
    }

    fn addr_go_inner(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // An agent's name (claude, codex, gemini…) opens that agent, not a site.
        let word = text.trim().to_lowercase();
        let first = word.split_whitespace().next().unwrap_or("").to_string();
        let rest = word[first.len()..].trim().to_string();
        let alias = agent_alias;
        if let Some(a) = alias(&word).or_else(|| alias(&first)) {
            let prompt = (alias(&word).is_none() && !rest.is_empty()).then(|| text.trim()[first.len()..].trim().to_string());
            self.launch_agent_with(a, None, prompt, window, cx);
            return cx.notify();
        }
        // Any other program you have (agy, htop, lazygit…): a new terminal running it.
        if is_program(&first) {
            let cwd = self.active_cwd(cx);
            let id = self.spawn_term(cwd, Some(text.trim().to_string()), window, cx);
            self.place(id, None, window, cx);
            return cx.notify();
        }
        let url = web::normalize(text);
        if let Some(p) = self.addr_web() {
            if let Some(w) = self.web_view(p) {
                w.load(&url);
                self.web_use = Some(p);
                return;
            }
        }
        let Some(wv) = WebView::new(window, &url) else { return };
        let id = self.fresh_id();
        self.sessions.push(Session { id, ws: 0, kind: Kind::Web(wv), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: None });
        self.place(id, None, window, cx);
        self.web_use = Some(id);
        cx.notify();
    }

    fn start_edit(&mut self, id: u64, kind: EditKind, cx: &mut Context<Self>) {
        // Canvas fields: a card's role, an item's text, a new agent's role.
        let board_text = match kind {
            EditKind::Role => Some(self.session(id).and_then(|s| s.role.clone()).unwrap_or_default()),
            EditKind::NewAgent => Some(String::new()),
            EditKind::Text => self.cur_ws().and_then(|wi| self.workspaces[wi].board.items.iter().find(|i| i.id == id)).map(|i| match &i.kind {
                CKind::Note(t) | CKind::Frame(t, _) | CKind::Channel(t) => t.clone(),
                _ => String::new(),
            }),
            _ => None,
        };
        if kind == EditKind::Ws {
            let Some(w) = self.workspaces.iter().find(|w| w.id == id) else { return };
            let t = w.label.clone().unwrap_or_else(|| short(&w.path));
            self.edit_fresh = true;
            self.editing = Some((id, t.to_string(), kind));
            return cx.notify();
        }
        if let Some(t) = board_text {
            self.edit_fresh = false;
            self.editing = Some((id, t, kind));
            return cx.notify();
        }
        let initial = match (kind, self.session(id)) {
            (EditKind::Url, Some(Session { kind: Kind::Web(w), .. })) => w.url(),
            (_, Some(s)) => s.title(cx).to_string(),
            _ => return,
        };
        self.edit_fresh = !initial.is_empty();
        // A page you clicked holds the keyboard: the address bar takes it back.
        if let Some(Session { kind: Kind::Web(w), .. }) = self.session(id) {
            w.release_keys();
        }
        self.editing = Some((id, initial, kind));
        self.sync_web_focus();
        cx.notify();
    }

    /// The address bar's autocomplete: the rest of the address, from your history.
    fn url_ghost(&self) -> Option<String> {
        let (_, buf, kind) = self.editing.as_ref()?;
        if *kind != EditKind::Url || self.edit_fresh || self.ghost_off || buf.is_empty() {
            return None;
        }
        // "claude" opens Claude, not claude.ai: no completing a command into a site.
        if self.editing.as_ref().is_some_and(|e| e.0 == ADDR_EDIT) && addr_is_command(buf) {
            return None;
        }
        crate::history::complete(buf)
    }

    fn commit_edit(&mut self) {
        let Some((id, text, kind)) = self.editing.take() else { return };
        match kind {
            EditKind::Text => {
                if let Some(wi) = self.cur_ws() {
                    if let Some(it) = self.workspaces[wi].board.items.iter_mut().find(|i| i.id == id) {
                        let t = text.trim().to_string();
                        match &mut it.kind {
                            CKind::Note(x) | CKind::Frame(x, _) => *x = t,
                            _ => {}
                        }
                    }
                }
                return;
            }
            EditKind::Role => {
                let t = text.trim().to_string();
                let Some(i) = self.idx(id) else { return };
                let old = self.sessions[i].role.clone().unwrap_or_default();
                self.sessions[i].role = (!t.is_empty()).then(|| t.clone());
                // An agent already running hears its new job.
                if !t.is_empty() && t != old && self.sessions[i].agent.is_some() {
                    self.role_say.push((id, format!("[papel definido no canvas do Velvet] A partir de agora o seu papel é: {t}")));
                }
                return;
            }
            EditKind::NewAgent => {
                self.pending_agent = Some(text.trim().to_string());
                return;
            }
            EditKind::Ws => {
                let t = text.trim();
                if let Some(w) = self.workspaces.iter_mut().find(|w| w.id == id) {
                    w.label = (!t.is_empty()).then(|| t.to_string().into());
                }
                return;
            }
            _ => {}
        }
        let Some(i) = self.idx(id) else { return };
        match kind {
            EditKind::Name => {
                let t = text.trim();
                self.sessions[i].name = if t.is_empty() { None } else { Some(t.to_string().into()) };
            }
            EditKind::Url => {
                if let Kind::Web(w) = &self.sessions[i].kind {
                    if !text.trim().is_empty() {
                        w.load(&web::normalize(&text));
                    }
                }
            }
            _ => {}
        }
    }

    // ---------- drags ----------

    /// Takes a session out of wherever it lives and splits it next to `target`
    /// (in the target's workspace). Without a target it joins the current workspace.
    fn move_session(&mut self, id: u64, target: Option<u64>, dir: Dir, after: bool, window: &mut Window, cx: &mut Context<Self>) {
        if target == Some(id) {
            return;
        }
        let dest = target.and_then(|t| self.session(t)).map(|s| s.ws).or_else(|| self.cur_ws().map(|w| self.workspaces[w].id));
        let (Some(dest), Some(old)) = (dest, self.session(id).map(|s| s.ws)) else { return };
        if let Some(wi) = self.ws_idx(old) {
            let w = &mut self.workspaces[wi];
            w.layout = w.layout.take().and_then(|l| l.remove(id));
            w.floats.retain(|f| f.id != id);
            if w.zoom == Some(id) {
                w.zoom = None;
            }
            if w.order().is_empty() && w.id != dest {
                self.workspaces.remove(wi);
            }
        }
        let Some(di) = self.ws_idx(dest) else { return };
        let w = &mut self.workspaces[di];
        w.zoom = None;
        let t = target.filter(|t| w.layout.as_ref().is_some_and(|l| l.contains(*t))).or_else(|| {
            let mut v = vec![];
            if let Some(l) = &w.layout {
                l.leaves(&mut v);
            }
            v.last().copied()
        });
        match (&mut w.layout, t) {
            (Some(l), Some(t)) => {
                l.split(t, id, dir, after);
            }
            _ => w.layout = Some(Node::Leaf(id)),
        }
        if let Some(i) = self.idx(id) {
            self.sessions[i].ws = dest;
        }
        self.select(id, window, cx);
    }

    fn open_session_menu(&mut self, id: u64, at: Point<Pixels>, cx: &mut Context<Self>) {
        // Split next to what was on screen before this click selected the row.
        let before = if self.prev_active != 0 && self.prev_active != id { self.prev_active } else { self.active };
        self.menu_target = (before != id && self.session(before).is_some()).then_some(before);
        self.menu_anchor = at;
        self.menu = Menu::None;
        self.toggle_menu(Menu::Session(id), cx);
    }

    fn start_pane_drag(&mut self, id: u64, pos: Point<Pixels>) {
        let origin = self
            .pane_rects
            .iter()
            .find(|p| p.0 == id)
            .map(|p| p.1.origin)
            .or_else(|| self.cur_ws().and_then(|w| self.workspaces[w].floats.iter().find(|f| f.id == id).map(|f| f.b.origin)));
        if let Some(o) = origin {
            let docks = self.pane_rects.iter().any(|p| p.0 == id);
            self.drag = Some(Drag::Pane { id, grab: pos - o, start: pos, moved: false, docks });
        }
    }

    fn drag_move(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.as_mut() else { return };
        match drag {
            Drag::Divider { ws, path, dir, area } => {
                let r = match dir {
                    Dir::Row => (pos.x - area.origin.x) / area.size.width,
                    Dir::Col => (pos.y - area.origin.y) / area.size.height,
                };
                let (ws, path) = (*ws, path.clone());
                if let Some(wi) = self.ws_idx(ws) {
                    if let Some(l) = self.workspaces[wi].layout.as_mut() {
                        l.set_ratio(&path, r);
                    }
                }
            }
            Drag::Resize { id, start, from, edges } => {
                let (id, d, from, (ex, ey)) = (*id, pos - *start, *from, *edges);
                let (min_w, min_h) = (px(280.), px(170.));
                if let Some(wi) = self.cur_ws() {
                    if let Some(f) = self.workspaces[wi].floats.iter_mut().find(|f| f.id == id) {
                        // The opposite edge stays put, like any Mac window.
                        let (mut x, mut w) = (from.origin.x, from.size.width);
                        match ex {
                            1 => w = (from.size.width + d.x).max(min_w),
                            -1 => {
                                w = (from.size.width - d.x).max(min_w);
                                x = from.right() - w;
                            }
                            _ => {}
                        }
                        let (mut y, mut h) = (from.origin.y, from.size.height);
                        match ey {
                            1 => h = (from.size.height + d.y).max(min_h),
                            -1 => {
                                y = (from.origin.y + d.y).max(px(TITLEBAR_H)).min(from.bottom() - min_h);
                                h = from.bottom() - y;
                            }
                            _ => {}
                        }
                        f.b = Bounds::new(point(x, y), gpui::size(w, h));
                    }
                }
            }
            Drag::Row { id, start, moved } => {
                let d = pos - *start;
                if !*moved && f32::from(d.x).abs() + f32::from(d.y).abs() < 6.0 {
                    return;
                }
                *moved = true;
                let id = *id;
                self.drop = self.drop_at(pos).filter(|d| d.target != Some(id));
            }
            Drag::Pan { last } => {
                let d = pos - *last;
                *last = pos;
                return self.pan(d, cx);
            }
            Drag::Item { id, grab } => {
                let (id, grab) = (*id, *grab);
                if let Some(wi) = self.cur_ws() {
                    let w = &mut self.workspaces[wi];
                    if let Some(it) = w.board.items.iter().find(|i| i.id == id) {
                        let (from, d) = (it.b, (pos - grab) - it.b.origin);
                        // A part of the pipeline carries what sits inside it.
                        if matches!(it.kind, CKind::Frame(..)) {
                            let inside = |b: &Bounds<Pixels>| from.contains(&b.center());
                            for f in w.floats.iter_mut().filter(|f| inside(&f.b)) {
                                f.b.origin = f.b.origin + d;
                            }
                            for o in w.board.items.iter_mut().filter(|o| o.id != id && !matches!(o.kind, CKind::Frame(..)) && inside(&o.b)) {
                                o.b.origin = o.b.origin + d;
                            }
                        }
                        if let Some(it) = w.board.items.iter_mut().find(|i| i.id == id) {
                            it.b.origin = it.b.origin + d;
                        }
                    }
                }
            }
            Drag::Cable { at, .. } => {
                *at = pos;
            }
            Drag::Erase => {
                self.board_erase(pos);
            }
            Drag::Ink => {
                if let Some(wi) = self.cur_ws() {
                    if let Some(st) = self.workspaces[wi].board.strokes.last_mut().map(|s| &mut s.pts) {
                        if st.last().is_none_or(|l| f32::from(l.x - pos.x).abs() + f32::from(l.y - pos.y).abs() > 1.5) {
                            st.push(pos);
                        }
                    }
                }
            }
            Drag::ItemSize { id, start, from } => {
                let (id, d, from) = (*id, pos - *start, *from);
                if let Some(wi) = self.cur_ws() {
                    if let Some(it) = self.workspaces[wi].board.items.iter_mut().find(|i| i.id == id) {
                        it.b.size = gpui::size((from.width + d.x).max(px(120.)), (from.height + d.y).max(px(70.)));
                    }
                }
            }
            Drag::Tab { id, start, grab, at, moved } => {
                *at = pos;
                let d = pos - *start;
                if !*moved && f32::from(d.x).abs() + f32::from(d.y).abs() < 4.0 {
                    return;
                }
                *moved = true;
                let (id, grab) = (*id, *grab);
                let Some(wi) = self.cur_ws() else { return };
                let a = self.tab_area.get();
                let (ids, w, scroll) = self.tab_layout(wi);
                let (top, bot) = (a.origin.y, a.origin.y + a.size.height);
                if pos.y >= top - px(30.) && pos.y <= bot + px(30.) {
                    // Sideways: it takes the slot its middle is over.
                    let mid = f32::from(pos.x - a.origin.x - grab) + w / 2.0 + scroll;
                    let to = ((mid / w).floor().max(0.0) as usize).min(ids.len().saturating_sub(1));
                    let tabs = &mut self.workspaces[wi].tabs;
                    *tabs = ids;
                    if let Some(from) = tabs.iter().position(|&t| t == id) {
                        if from != to {
                            let t = tabs.remove(from);
                            tabs.insert(to, t);
                        }
                    }
                    return cx.notify();
                }
                // Pulled out of the strip: it tears off into a floating pane under the mouse.
                self.detach(id, None);
                self.pane_rects.retain(|p| p.0 != id);
                let mut g = point(grab, px(14.));
                if let Some(f) = self.workspaces[wi].floats.iter_mut().find(|f| f.id == id) {
                    f.minimized = false;
                    g.x = g.x.min(f.b.size.width - px(70.)).max(px(0.));
                    f.b.origin = pos - g;
                }
                self.active = id;
                self.drag = Some(Drag::Pane { id, grab: g, start: pos, moved: true, docks: false });
                return cx.notify();
            }
            Drag::Pane { id, grab, start, moved, docks } => {
                let d = pos - *start;
                if !*moved && f32::from(d.x).abs() + f32::from(d.y).abs() < 5.0 {
                    return;
                }
                *moved = true;
                let (id, mut grab, docks) = (*id, *grab, *docks);
                let tiled = self.pane_rects.iter().any(|p| p.0 == id);
                if tiled {
                    self.detach(id, None);
                    if let Some(wi) = self.cur_ws() {
                        if let Some(f) = self.workspaces[wi].floats.iter().find(|f| f.id == id) {
                            grab = point(grab.x.min(f.b.size.width - px(70.)), px(14.));
                        }
                    }
                    if let Some(Drag::Pane { grab: g, .. }) = self.drag.as_mut() {
                        *g = grab;
                    }
                    self.pane_rects.retain(|p| p.0 != id);
                }
                let c = self.content;
                let free = self.board_on();
                if let Some(wi) = self.cur_ws() {
                    if let Some(f) = self.workspaces[wi].floats.iter_mut().find(|f| f.id == id) {
                        let mut o = pos - grab;
                        if free {
                            // On the board a card goes anywhere: the board moves to find it again.
                            f.b.origin = o;
                            return cx.notify();
                        }
                        o.x = o.x.clamp(px(0.), (c.origin.x + c.size.width - px(60.)).max(px(0.)));
                        o.y = o.y.clamp(px(TITLEBAR_H), (c.origin.y + c.size.height - px(HEAD_H)).max(px(TITLEBAR_H)));
                        f.b.origin = o;
                    }
                }
                // Like a Safari tab: dragged back over the strip it goes back in as a tab (and the
                // same drag slides it among the others); over another pane's title bar it snaps in.
                let bm = self.cur_ws().is_some_and(|w| self.workspaces[w].browse.is_some());
                let bar = self.config.tabs_top && self.sidebar_open && !bm;
                let a = self.tab_area.get();
                let over_bar = bar && a.size.width > px(1.) && pos.y >= a.origin.y - px(4.) && pos.y <= a.origin.y + a.size.height + px(4.) && pos.x >= a.origin.x - px(40.);
                if !tiled && over_bar {
                    if let Some(wi) = self.cur_ws() {
                        let target = self.pane_rects.iter().filter(|p| p.0 != id).max_by(|x, y| {
                            let (ax, ay) = (f32::from(x.1.size.width) * f32::from(x.1.size.height), f32::from(y.1.size.width) * f32::from(y.1.size.height));
                            ax.partial_cmp(&ay).unwrap_or(std::cmp::Ordering::Equal)
                        }).map(|p| p.0);
                        let dir = target.map(|t| self.auto_dir(t)).unwrap_or(Dir::Row);
                        let w = &mut self.workspaces[wi];
                        w.floats.retain(|f| f.id != id);
                        match (&mut w.layout, target) {
                            (Some(l), Some(t)) => { l.split(t, id, dir, true); }
                            _ => w.layout = Some(Node::Leaf(id)),
                        }
                        let (mut ids, tw, scroll) = self.tab_layout(wi);
                        ids.retain(|&t| t != id);
                        let at = ((f32::from(pos.x - a.origin.x) + scroll) / tw).floor().max(0.0) as usize;
                        ids.insert(at.min(ids.len()), id);
                        self.workspaces[wi].tabs = ids;
                        self.tab_anim.insert(id, (f32::from(pos.x - a.origin.x) - tw / 2.0, tw));
                        self.active = id;
                        self.drag = Some(Drag::Tab { id, start: pos, grab: px(tw / 2.0), at: pos, moved: true });
                        self.drop = None;
                        return cx.notify();
                    }
                }
                let over_head = self.pane_rects.iter().find(|(p, r)| *p != id && r.contains(&pos) && pos.y < r.origin.y + px(HEAD_H)).map(|p| p.0);
                if !tiled && over_head.is_some() {
                    let target = over_head;
                    if let Some(wi) = self.cur_ws() {
                        let w = &mut self.workspaces[wi];
                        w.floats.retain(|f| f.id != id);
                        match (&mut w.layout, target) {
                            (Some(l), Some(t)) => { l.split(t, id, Dir::Row, true); }
                            _ => w.layout = Some(Node::Leaf(id)),
                        }
                    }
                    self.drag = Some(Drag::Row { id, start: pos, moved: true });
                    self.drop = None;
                    return cx.notify();
                }
                let _ = docks;
                self.drop = self.drop_at(pos);
            }
        }
        cx.notify();
    }

    /// Hovering a dragged pane near the edge of another pane offers that half.
    fn drop_at(&self, pos: Point<Pixels>) -> Option<Drop> {
        if self.pane_rects.is_empty() {
            let c = self.content;
            return c.contains(&pos).then(|| Drop { target: None, dir: Dir::Row, after: true, rect: c });
        }
        for &(id, r) in &self.pane_rects {
            if !r.contains(&pos) {
                continue;
            }
            let fx = (pos.x - r.origin.x) / r.size.width;
            let fy = (pos.y - r.origin.y) / r.size.height;
            let edges = [(fx, Dir::Row, false), (1.0 - fx, Dir::Row, true), (fy, Dir::Col, false), (1.0 - fy, Dir::Col, true)];
            let (d, dir, after) = edges.into_iter().fold((f32::MAX, Dir::Row, true), |m, e| if e.0 < m.0 { e } else { m });
            if d > 0.34 {
                return None;
            }
            let (w, h) = (r.size.width, r.size.height);
            let rect = match (dir, after) {
                (Dir::Row, false) => Bounds::new(r.origin, gpui::size(w / 2.0, h)),
                (Dir::Row, true) => Bounds::new(point(r.origin.x + w / 2.0, r.origin.y), gpui::size(w / 2.0, h)),
                (Dir::Col, false) => Bounds::new(r.origin, gpui::size(w, h / 2.0)),
                (Dir::Col, true) => Bounds::new(point(r.origin.x, r.origin.y + h / 2.0), gpui::size(w, h / 2.0)),
            };
            return Some(Drop { target: Some(id), dir, after, rect });
        }
        None
    }

    /// Let go near an edge of the screen, a floating pane sticks to it (in a corner, to both),
    /// gliding the last bit, like Picture in Picture. Anywhere else it stays where it was put.
    fn snap_float(&mut self, id: u64) {
        const MAGNET: f32 = 90.0;
        const GAP: f32 = 12.0;
        let c = self.content;
        let Some(wi) = self.cur_ws() else { return };
        let Some(f) = self.workspaces[wi].floats.iter_mut().find(|f| f.id == id) else { return };
        let (l, t) = (c.origin.x + px(GAP), c.origin.y.max(px(TITLEBAR_H)) + px(GAP));
        let (r, b) = (c.right() - px(GAP) - f.b.size.width, c.bottom() - px(GAP) - f.b.size.height);
        let o = f.b.origin;
        let mut to = o;
        if f32::from(o.x - l).abs() < MAGNET || o.x < l {
            to.x = l;
        } else if f32::from(r - o.x).abs() < MAGNET || o.x > r {
            to.x = r.max(l);
        }
        if f32::from(o.y - t).abs() < MAGNET || o.y < t {
            to.y = t;
        } else if f32::from(b - o.y).abs() < MAGNET || o.y > b {
            to.y = b.max(t);
        }
        if to != o {
            f.b.origin = to;
            self.float_glide = Some((id, o, Instant::now()));
        }
    }

    fn drag_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let drag = self.drag.take();
        let drop = self.drop.take();
        // A cable let go over a card or an item: they're connected (again: disconnected).
        if let Some(Drag::Cable { from, at }) = &drag {
            let (from, at) = (*from, *at);
            if let Some(wi) = self.cur_ws() {
                let w = &self.workspaces[wi];
                let hit = w.floats.iter().rev().filter(|f| !f.minimized).find(|f| f.b.contains(&at)).map(|f| f.id).or_else(|| {
                    w.board.items.iter().rev().filter(|i| !matches!(i.kind, CKind::Frame(..))).find(|i| i.b.contains(&at)).map(|i| i.id)
                });
                if let Some(to) = hit.filter(|&t| t != from) {
                    self.board_cable(from, to, cx);
                }
            }
            return cx.notify();
        }
        if let (Some(Drag::Row { id, moved: true, .. }), Some(d)) = (&drag, &drop) {
            let (id, target, dir, after) = (*id, d.target, d.dir, d.after);
            self.move_session(id, target, dir, after, window, cx);
            return cx.notify();
        }
        if let Some(Drag::Tab { id, moved: true, .. }) = &drag {
            let id = *id;
            self.tab_press_edit = false;
            self.select(id, window, cx);
            return cx.notify();
        }
        // Safari: a click on the tab you're already on turns it into the address field.
        if let Some(Drag::Tab { moved: false, .. }) = &drag {
            if std::mem::take(&mut self.tab_press_edit) {
                self.start_addr_edit(cx);
                return cx.notify();
            }
        }
        // A tab that snapped in while dragging: it's the one you're on now.
        if let Some(Drag::Row { id, moved: true, .. }) = &drag {
            let id = *id;
            self.select(id, window, cx);
            return cx.notify();
        }
        if let (Some(Drag::Pane { id, moved: true, .. }), None) = (&drag, &drop) {
            if !self.board_on() {
                self.snap_float(*id);
            }
        }
        if let (Some(Drag::Pane { id, moved: true, .. }), Some(d)) = (drag, drop) {
            if let Some(wi) = self.cur_ws() {
                let w = &mut self.workspaces[wi];
                w.floats.retain(|f| f.id != id);
                match (&mut w.layout, d.target) {
                    (Some(l), Some(t)) => {
                        l.split(t, id, d.dir, d.after);
                    }
                    _ => w.layout = Some(Node::Leaf(id)),
                }
                self.select(id, window, cx);
            }
        }
        cx.notify();
    }

    // ---------- chrome state ----------

    fn sidebar_t(&self) -> f32 {
        let k = (self.sidebar_at.elapsed().as_secs_f32() * 1000.0 / SIDEBAR_MS).min(1.0);
        let target = if self.sidebar_open { 1.0 } else { 0.0 };
        self.sidebar_from + (target - self.sidebar_from) * ease_out(k)
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_from = self.sidebar_t();
        self.sidebar_open = !self.sidebar_open;
        self.sidebar_at = Instant::now();
        cx.notify();
    }

    fn toggle_menu(&mut self, m: Menu, cx: &mut Context<Self>) {
        let fam = |x: Menu| match x { Menu::Keys | Menu::Sounds(_) => Menu::Settings, Menu::Templates | Menu::Hosts => Menu::Plus, o => o };
        let just_shut = self.menu_shut.take().is_some_and(|(s, t)| fam(s) == fam(m) && t.elapsed().as_millis() < 400);
        let was = self.menu;
        self.menu = if self.menu == m || just_shut { Menu::None } else { m };
        // Inside the same menu (Settings ⇄ Shortcuts, Sounds): the page slides like an iPhone's.
        let sub = |x: Menu| matches!(x, Menu::Keys | Menu::Sounds(_) | Menu::Templates | Menu::Hosts);
        self.menu_dir = if was != Menu::None && self.menu != Menu::None && fam(was) == fam(self.menu) {
            if sub(self.menu) { 1.0 } else { -1.0 }
        } else {
            0.0
        };
        self.menu_seq += 1;
        self.menu_at = Instant::now();
        if m == Menu::Plus {
            self.plus_at = None;
        }
        self.query.clear();
        self.flow = None;
        self.sel = 0;
        self.edit_fresh = false;
        self.label_editing = false;
        self.rebinding = None;
        if m == Menu::Hosts {
            self.hosts = ssh_hosts();
        }
        cx.notify();
    }

    fn agent_item(a: usize) -> Item {
        // A › says a second step follows: choosing which account.
        Item { label: AGENTS[a].name.into(), icon: AGENTS[a].icon, color: gpui::rgba(AGENTS[a].color).into(), hint: has_accounts(a).then_some("›"), action: Action::Agent(a) }
    }

    fn palette_items(&self) -> Vec<Item> {
        let mut v = vec![
            Item { label: "New terminal".into(), icon: "terminal", color: theme::green(), hint: Some("⌘T"), action: Action::NewTerminal },
            Item { label: "Split right".into(), icon: "columns", color: theme::icon(), hint: Some("⌘D"), action: Action::Split(Dir::Row) },
            Item { label: "Split down".into(), icon: "rows", color: theme::icon(), hint: Some("⇧⌘D"), action: Action::Split(Dir::Col) },
            Item { label: "Talk (Whisper)".into(), icon: "mic", color: theme::icon(), hint: Some("⇧⌘Space"), action: Action::Voice },
            Item { label: "Send image or file…".into(), icon: "image", color: theme::icon(), hint: Some("⇧⌘I"), action: Action::Attach },
            Item { label: "Show / hide images".into(), icon: "eye", color: theme::icon(), hint: None, action: Action::Shots },
            Item { label: "Arrange panes in a grid".into(), icon: "grid", color: theme::icon(), hint: Some("⇧⌘G"), action: Action::Grid },
            Item { label: "Rename terminal".into(), icon: "pencil", color: theme::icon(), hint: None, action: Action::Rename },
            Item { label: "Float terminal".into(), icon: "move", color: theme::icon(), hint: None, action: Action::Float },
            Item { label: "Zoom terminal".into(), icon: "maximize", color: theme::icon(), hint: Some("⇧⌘↩"), action: Action::Zoom },
            Item { label: "New workspace".into(), icon: "folder", color: theme::purple(), hint: Some("⌘N"), action: Action::NewWorkspace },
            Item { label: "Browser".into(), icon: "globe", color: theme::blue(), hint: Some("⇧⌘B"), action: Action::Browser },
            Item { label: "Editor".into(), icon: "file-code", color: theme::icon(), hint: Some("⇧⌘E"), action: Action::Editor },
            Item { label: "Remote hosts…".into(), icon: "server", color: theme::icon(), hint: Some("⇧⌘R"), action: Action::ToggleMenu(Menu::Hosts) },
            Item { label: "Project templates…".into(), icon: "template", color: theme::icon(), hint: None, action: Action::ToggleMenu(Menu::Templates) },
            Item { label: "Toggle sidebar".into(), icon: "panel-left", color: theme::icon(), hint: Some("⌘B"), action: Action::ToggleSidebar },
            Item { label: if self.config.tabs_top { "Tabs in the sidebar".into() } else { "Tabs on top".into() }, icon: "columns", color: theme::icon(), hint: None, action: Action::TabsTop(!self.config.tabs_top) },
            Item { label: "Next terminal".into(), icon: "chevron-right", color: theme::icon(), hint: Some("⌘]"), action: Action::Next },
            Item { label: "Previous terminal".into(), icon: "chevron-left", color: theme::icon(), hint: Some("⌘["), action: Action::Prev },
            Item { label: "Copy terminal output".into(), icon: "copy", color: theme::icon(), hint: None, action: Action::Copy },
            Item { label: "Clear terminal".into(), icon: "x", color: theme::icon(), hint: Some("⌘K"), action: Action::Clear },
            Item { label: "Close terminal".into(), icon: "x", color: theme::icon(), hint: Some("⌘W"), action: Action::Close },
            Item { label: "Toggle full screen".into(), icon: "scan", color: theme::icon(), hint: None, action: Action::Fullscreen },
            Item { label: "Free up disk space (Mole)".into(), icon: "hard-drive", color: theme::green(), hint: None, action: Action::FixStorage },
            Item { label: "Settings…".into(), icon: "settings", color: theme::icon(), hint: Some("⌘,"), action: Action::ToggleMenu(Menu::Settings) },
            Item { label: "Keyboard shortcuts…".into(), icon: "command", color: theme::icon(), hint: None, action: Action::ToggleMenu(Menu::Keys) },
            Item { label: "Add project…".into(), icon: "folder-plus", color: theme::icon(), hint: None, action: Action::AddProject },
        ];
        for &a in &self.agents {
            let mut it = Self::agent_item(a);
            it.label = format!("Start {}", AGENTS[a].name).into();
            v.push(it);
        }
        for (i, p) in self.saved.iter().enumerate() {
            v.push(Item { label: format!("Open {}", p.name).into(), icon: "folder", color: gpui::rgba(theme::FOLDER_COLORS[i % 5]).into(), hint: None, action: Action::Project(i) });
        }
        v.push(Item { label: "New channel".into(), icon: "hash", color: theme::icon(), hint: None, action: Action::ChanCreate });

        if !self.wa_paired {
            v.push(Item { label: "Connect WhatsApp…".into(), icon: "message", color: theme::green(), hint: None, action: Action::ToggleMenu(Menu::Settings) });
        }
        let q = fold(self.query.trim());
        self.smart.borrow_mut().clear();
        let mut flows: Vec<Item> = vec![];
        for (k, label, ic) in [
            (FlowKind::Wa, "Send WhatsApp message…", "message"),
            (FlowKind::WaFile, "Send photo or file on WhatsApp…", "paperclip"),
            (FlowKind::Chan, "Message a channel…", "hash"),
        ] {
            let mut sm = self.smart.borrow_mut();
            sm.push(Smart::Start(k));
            flows.push(Item { label: label.into(), icon: ic, color: if k == FlowKind::Chan { theme::blue() } else { theme::green() }, hint: Some("›"), action: Action::Smart(sm.len() - 1) });
        }
        if let Some(f) = &self.flow {
            return self.flow_items(f, &q);
        }
        // The walk-through actions lead the list (and match like the rest).
        let v: Vec<Item> = flows.into_iter().chain(v).collect();
        if q.is_empty() {
            return v;
        }
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut out = self.smart_items(&q);
        // Everything else: every word has to show up in the name or its Portuguese words.
        let mut scored: Vec<(i32, Item)> = v
            .into_iter()
            .filter_map(|it| {
                let label = fold(&it.label);
                let hay = format!("{label} {}", aliases(&it.label));
                if !words.iter().all(|w| hay.contains(w)) {
                    return None;
                }
                let score = if label.starts_with(&q) { 0 } else if label.contains(&q) { 1 } else { 2 };
                Some((score, it))
            })
            .collect();
        scored.sort_by_key(|x| x.0);
        out.extend(scored.into_iter().map(|x| x.1));
        // Never a dead end: what you typed goes to the pane you're on.
        if out.is_empty() {
            if let Some(s) = self.session(self.active).filter(|s| s.term().is_some()) {
                let raw = self.query.trim().to_string();
                let short: String = if raw.chars().count() > 40 { format!("{}…", raw.chars().take(40).collect::<String>()) } else { raw.clone() };
                let (label, icon) = match s.agent {
                    Some(a) => (format!("Send “{short}” to {}", AGENTS[a].name), "message"),
                    None => (format!("Run “{short}” in this terminal"), "terminal"),
                };
                let mut sm = self.smart.borrow_mut();
                sm.push(Smart::Type(raw));
                out.push(Item { label: label.into(), icon, color: theme::icon(), hint: Some("↩"), action: Action::Smart(sm.len() - 1) });
            }
        }
        out
    }

    /// Reads what you typed as a request: "manda pro Dany oi", "#front bora", "canal novo design",
    /// "fundo branco", a terminal's or a channel's name…
    fn smart_items(&self, q: &str) -> Vec<Item> {
        let mut out: Vec<Item> = vec![];
        let push = |out: &mut Vec<Item>, s: Smart, label: String, ic: &'static str, color: Hsla| {
            let mut sm = self.smart.borrow_mut();
            sm.push(s);
            out.push(Item { label: label.into(), icon: ic, color, hint: Some("↩"), action: Action::Smart(sm.len() - 1) });
        };
        let green: Hsla = theme::green();
        let raw = self.query.trim();

        // WhatsApp: "manda pro dany oi tudo bem", "whats dany: oi", "msg dany oi".
        const VERBS: [&str; 22] = [
            "manda mensagem pro ", "manda mensagem pra ", "mensagem pro ", "mensagem pra ", "mensagem para ", "manda pro ", "manda pra ", "mandar pro ", "mandar pra ",
            "envia pro ", "envia pra ", "enviar pro ", "enviar pra ", "fala pro ", "fala pra ", "whatsapp ", "whats ", "wpp ", "zap ", "msg ", "message ", "send to ",
        ];
        let verb = VERBS.iter().find(|v| q.starts_with(*v));
        let rest = verb.map(|v| &q[v.len()..]).unwrap_or(q);
        let raw_rest = verb.map(|v| raw.get(v.len()..).unwrap_or("")).unwrap_or(raw);
        let file_words = ["arquivo", "file", "print", "imagem", "foto", "screenshot"];
        let wants_file = file_words.iter().any(|w| q.split_whitespace().any(|x| x == *w));
        if self.wa_paired {
            for (chat, name) in &self.config.favorites {
                let n = fold(name);
                let first = n.split_whitespace().next().unwrap_or(&n).to_string();
                // Longest way of saying the name that starts what's left ("dany", "dany silva").
                let hit = [n.clone(), first.clone()].into_iter().find(|k| !k.is_empty() && (rest == k.as_str() || rest.starts_with(&format!("{k} ")) || rest.starts_with(&format!("{k}:")) || rest.starts_with(&format!("{k},"))));
                // Or the start of the first name: "dany" for "Danyzika".
                let tok = rest.split(|c: char| c.is_whitespace() || c == ':' || c == ',').next().unwrap_or("").to_string();
                let hit = hit.or_else(|| (tok.len() >= 3 && first.starts_with(&tok)).then(|| tok.clone()));
                let mentioned = q.split_whitespace().any(|w| w.len() >= 3 && first.starts_with(w));
                if let Some(k) = hit.filter(|_| !wants_file) {
                    let text = raw_rest.get(k.len()..).unwrap_or("").trim_start_matches([':', ',', ' ']).trim().to_string();
                    if !text.is_empty() {
                        push(&mut out, Smart::WaText(chat.clone(), name.clone(), text.clone()), format!("WhatsApp {name}: “{text}”"), "message", green);
                    } else {
                        push(&mut out, Smart::Fill(format!("manda pro {} ", first)), format!("Message {name} on WhatsApp…"), "message", green);
                        if let Some(shot) = self.fresh_shot.as_ref().map(|f| f.0.clone()) {
                            push(&mut out, Smart::WaFiles(chat.clone(), name.clone(), vec![shot]), format!("Send your last screenshot to {name}"), "image", green);
                        }
                        push(&mut out, Smart::WaPick(chat.clone(), name.clone()), format!("Send a file to {name}…"), "paperclip", green);
                    }
                } else if mentioned && wants_file {
                    if let Some(shot) = self.fresh_shot.as_ref().map(|f| f.0.clone()) {
                        push(&mut out, Smart::WaFiles(chat.clone(), name.clone(), vec![shot]), format!("Send your last screenshot to {name}"), "image", green);
                    }
                    push(&mut out, Smart::WaPick(chat.clone(), name.clone()), format!("Send a file to {name}…"), "paperclip", green);
                } else if verb.is_none() && (n.starts_with(q) || first.starts_with(q)) && q.len() >= 2 {
                    push(&mut out, Smart::Fill(format!("manda pro {} ", first)), format!("Message {name} on WhatsApp…"), "message", green);
                    push(&mut out, Smart::WaPick(chat.clone(), name.clone()), format!("Send a file to {name}…"), "paperclip", green);
                }
            }
        }

        // Your phone: "manda pro iphone", "celular".
        if self.remote.is_some() && ["iphone", "celular", "telefone", "phone"].iter().any(|w| q.contains(w)) {
            if let Some(shot) = self.fresh_shot.as_ref().map(|f| f.0.clone()) {
                push(&mut out, Smart::Phone(Some(shot)), "Send your last screenshot to iPhone".into(), "phone", theme::text());
            }
            push(&mut out, Smart::Phone(None), "Send a file to iPhone…".into(), "phone", theme::text());
        }

        // Channels: "#front bora", "front", "canal novo design".
        let groups: Vec<String> = self.team.lock().map(|r| r.groups.iter().map(|g| g.name.clone()).collect()).unwrap_or_default();
        for pre in ["novo canal ", "criar canal ", "canal novo ", "new channel ", "create channel "] {
            if let Some(name) = raw.get(pre.len()..).filter(|_| q.starts_with(pre)).map(str::trim).filter(|n| !n.is_empty()) {
                push(&mut out, Smart::NewChan(name.to_string()), format!("Create #{}", crate::team::slug_name(name)), "hash", theme::blue());
            }
        }
        if let Some(h) = q.strip_prefix('#') {
            let (name, text) = h.split_once(' ').unwrap_or((h, ""));
            let text_raw = raw.splitn(2, ' ').nth(1).unwrap_or("").trim();
            for (gi, g) in groups.iter().enumerate() {
                if fold(g).starts_with(name) {
                    if text.trim().is_empty() {
                        out.push(Item { label: format!("Open #{g}").into(), icon: "hash", color: theme::blue(), hint: Some("↩"), action: Action::ChanOpen(gi) });
                    } else {
                        push(&mut out, Smart::Post(g.to_string(), text_raw.to_string()), format!("Post in #{g}: “{text_raw}”"), "hash", theme::blue());
                    }
                }
            }
        } else if q.len() >= 2 {
            for (gi, g) in groups.iter().enumerate() {
                if fold(g).contains(q) {
                    out.push(Item { label: format!("Open #{g}").into(), icon: "hash", color: theme::blue(), hint: None, action: Action::ChanOpen(gi) });
                }
            }
        }

        // Terminals by name.
        if q.len() >= 2 {
            for s in &self.sessions {
                let t = s.name.clone().map(|n| n.to_string()).unwrap_or_default();
                let title = if t.is_empty() { s.agent.map(|a| AGENTS[a].name.to_string()).unwrap_or_default() } else { t };
                if !title.is_empty() && fold(&title).contains(q) {
                    let (ic, col) = s.icon();
                    out.push(Item { label: format!("Go to {title}").into(), icon: ic, color: col, hint: None, action: Action::Focus(s.id) });
                }
            }
        }

        // Settings in plain words.
        let has = |ws: &[&str]| ws.iter().any(|w| q.contains(w));
        if has(&["fundo", "background", "tema", "theme"]) || has(&["branco", "white", "preto", "black", "vidro", "glass", "transparente", "wallpaper"]) {
            for (name, label, words) in [
                ("white", "Background: White", &["branco", "white", "claro", "light"][..]),
                ("black", "Background: Black", &["preto", "black", "escuro", "dark"][..]),
                ("glass", "Background: Glass", &["vidro", "glass", "transparente", "liquid"][..]),
                ("photo", "Background: Photo…", &["foto", "photo", "imagem", "wallpaper", "papel de parede"][..]),
            ] {
                if words.iter().any(|w| q.contains(w)) || has(&["fundo", "background", "tema", "theme"]) && !has(&["branco", "white", "preto", "black", "vidro", "glass", "foto", "photo"]) {
                    out.push(Item { label: label.into(), icon: "sliders", color: theme::icon(), hint: None, action: Action::Backdrop(name) });
                }
            }
        }
        if has(&["abas", "tabs", "aba "]) || has(&["horizontal", "vertical"]) {
            let top = has(&["cima", "top", "horizontal", "topo"]);
            let side = has(&["lado", "lateral", "side", "vertical", "esquerda"]);
            if top || !side {
                out.push(Item { label: "Tabs on top".into(), icon: "columns", color: theme::icon(), hint: None, action: Action::TabsTop(true) });
            }
            if side || !top {
                out.push(Item { label: "Tabs in the sidebar".into(), icon: "panel-left", color: theme::icon(), hint: None, action: Action::TabsTop(false) });
            }
        }
        if has(&["fonte", "letra", "texto", "font", "text size"]) {
            if !has(&["menor", "diminuir", "smaller"]) {
                out.push(Item { label: "Bigger text".into(), icon: "plus", color: theme::icon(), hint: None, action: Action::FontSize(1) });
            }
            if !has(&["maior", "aumentar", "bigger"]) {
                out.push(Item { label: "Smaller text".into(), icon: "minus", color: theme::icon(), hint: None, action: Action::FontSize(-1) });
            }
        }
        out
    }

    /// The rows while an action walks you through: first whom, then what.
    fn flow_items(&self, f: &Flow, q: &str) -> Vec<Item> {
        let mut out = vec![];
        let push = |out: &mut Vec<Item>, s: Smart, label: String, ic: &'static str, color: Hsla, hint: Option<&'static str>| {
            let mut sm = self.smart.borrow_mut();
            sm.push(s);
            out.push(Item { label: label.into(), icon: ic, color, hint, action: Action::Smart(sm.len() - 1) });
        };
        let green = theme::green();
        match &f.to {
            None if f.kind == FlowKind::Chan => {
                let groups: Vec<String> = self.team.lock().map(|r| r.groups.iter().map(|g| g.name.clone()).collect()).unwrap_or_default();
                let typed = q.trim_start_matches('#').trim();
                let exact = groups.iter().any(|g| fold(g) == typed);
                for g in groups.into_iter().filter(|g| typed.is_empty() || fold(g).contains(typed)) {
                    push(&mut out, Smart::To(g.clone(), g.clone()), format!("#{g}"), "hash", theme::blue(), None);
                }
                // No channel by that name (or none at all yet): make it right here.
                if !typed.is_empty() && !exact {
                    push(&mut out, Smart::NewChan(typed.to_string()), format!("Create #{}", crate::team::slug_name(typed)), "plus", theme::blue(), Some("↩"));
                } else if out.is_empty() {
                    push(&mut out, Smart::Fill(String::new()), "No channels yet: type a name to create one".into(), "hash", theme::text_faint(), None);
                }
            }
            None => {
                // Favorites first, then whatever WhatsApp finds for the text.
                let mut seen: Vec<String> = vec![];
                for (id, name) in &self.config.favorites {
                    if q.is_empty() || fold(name).contains(q) {
                        seen.push(id.clone());
                        push(&mut out, Smart::To(id.clone(), name.clone()), name.clone(), "message", green, Some("★"));
                    }
                }
                for c in &self.flow_hits {
                    if !seen.contains(&c.id) && (q.is_empty() || fold(&c.name).contains(q)) {
                        seen.push(c.id.clone());
                        push(&mut out, Smart::To(c.id.clone(), c.name.clone()), c.name.clone(), "message", green, None);
                    }
                }
            }
            Some((_, name)) => {
                let text = self.query.trim().to_string();
                let n = f.files.len();
                if !text.is_empty() || n > 0 {
                    let what = match (text.is_empty(), n) {
                        (false, 0) => format!("Send “{text}”"),
                        (true, 1) => "Send 1 file".to_string(),
                        (true, n) => format!("Send {n} files"),
                        (false, n) => format!("Send “{text}” + {n} file{}", if n > 1 { "s" } else { "" }),
                    };
                    push(&mut out, Smart::FlowSend, format!("{what} to {name}"), "arrow-up", if f.kind == FlowKind::Chan { theme::blue() } else { green }, Some("↩"));
                }
                if let Some(shot) = self.fresh_shot.as_ref().map(|s| s.0.clone()).filter(|p| !f.files.contains(p)) {
                    push(&mut out, Smart::FlowAdd(Some(shot)), "Add your last screenshot".into(), "image", theme::icon(), None);
                }
                push(&mut out, Smart::FlowAdd(None), "Add photo or file…".into(), "paperclip", theme::icon(), None);
            }
        }
        out
    }

    /// Looks up WhatsApp chats for what's typed while picking whom.
    fn flow_search(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.flow else { return };
        if f.to.is_some() || f.kind == FlowKind::Chan || !self.wa_paired {
            return;
        }
        let q = self.query.trim().to_string();
        if q.len() < 2 {
            return;
        }
        // Waits for a pause in the typing: one search per word, not one per letter.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            if this.update(cx, |this, _| this.query.trim() != q).unwrap_or(true) {
                return;
            }
            let res = cx.background_executor().spawn({
                let q = q.clone();
                async move { whatsapp::find_chats(&q) }
            }).await;
            let _ = this.update(cx, |this, cx| {
                if this.query.trim() == q {
                    if let Ok(v) = res {
                        this.flow_hits = v;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// One step back: from the message to whom, from whom out of the action.
    fn flow_back(&mut self) {
        if let Some(f) = &mut self.flow {
            if f.to.is_some() {
                f.to = None;
                f.files.clear();
            } else {
                self.flow = None;
            }
        }
        self.query.clear();
        self.sel = 0;
    }

    fn run_smart(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.smart.borrow().get(i).cloned() else { return };
        match s {
            Smart::Start(k) => {
                if k != FlowKind::Chan && !self.wa_paired {
                    return self.run(Action::ToggleMenu(Menu::Settings), window, cx);
                }
                self.flow = Some(Flow { kind: k, to: None, files: vec![] });
                self.flow_hits.clear();
                self.query.clear();
                self.sel = 0;
                return cx.notify();
            }
            Smart::To(id, name) => {
                if let Some(f) = &mut self.flow {
                    f.to = Some((id, name));
                    // "Send a photo" goes straight to choosing it, unless a fresh screenshot is waiting.
                    if f.kind == FlowKind::WaFile {
                        if let Some(shot) = self.fresh_shot.as_ref().map(|s| s.0.clone()) {
                            f.files.push(shot);
                        }
                    }
                }
                self.query.clear();
                self.sel = 0;
                let pick = self.flow.as_ref().is_some_and(|f| f.kind == FlowKind::WaFile && f.files.is_empty());
                if pick {
                    return self.run_smart_add(None, cx);
                }
                return cx.notify();
            }
            Smart::FlowAdd(p) => return self.run_smart_add(p, cx),
            Smart::FlowSend => {
                let Some(f) = self.flow.take() else { return };
                let Some((to, name)) = f.to else { return };
                let text = self.query.trim().to_string();
                self.query.clear();
                self.menu = Menu::None;
                if f.kind == FlowKind::Chan {
                    self.chan = to;
                    self.chat_buf = text;
                    self.chat_files = f.files.iter().map(|p| p.to_string_lossy().to_string()).collect();
                    self.chat_thread = None;
                    self.chat_send();
                    self.chat_buf.clear();
                    return cx.notify();
                }
                let files = f.files;
                let task = cx.background_executor().spawn(async move {
                    if !files.is_empty() {
                        whatsapp::send_files(&to, &files)?;
                    }
                    if !text.is_empty() {
                        whatsapp::send_text(&to, &text)?;
                    }
                    Ok::<(), String>(())
                });
                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |this, cx| {
                        match res {
                            Ok(()) => alert::ring(&this.config.sound_done, false),
                            Err(e) => this.voice.error = Some((format!("WhatsApp {name}: {e}"), Instant::now())),
                        }
                        cx.notify();
                    });
                })
                .detach();
                return cx.notify();
            }
            Smart::Type(t) => {
                self.menu = Menu::None;
                self.query.clear();
                if let Some(v) = self.session(self.active).and_then(|s| s.term()).cloned() {
                    let v = v.read(cx);
                    v.paste(&t);
                    v.write(b"\r".to_vec());
                    v.focus(window);
                }
                return cx.notify();
            }
            Smart::Fill(t) => {
                self.query = t;
                self.edit_fresh = false;
                self.sel = 0;
                return cx.notify();
            }
            Smart::Post(chan, text) => {
                self.menu = Menu::None;
                self.chan = chan;
                self.chat_buf = text;
                self.chat_thread = None;
                self.chat_send();
                self.chat_buf.clear();
            }
            Smart::NewChan(name) => {
                let made = crate::team::create(&self.team, &name);
                self.chan = made;
                self.chat_buf.clear();
                self.chat_files.clear();
                self.chat_thread = None;
                self.menu = Menu::Channel;
                self.menu_at = Instant::now();
                self.chat_len.set(usize::MAX);
                self.chat_add = true;
                self.chat_del = false;
            }
            Smart::WaText(chat, name, text) => {
                self.menu = Menu::None;
                self.voice.error = None;
                let task = cx.background_executor().spawn(async move { whatsapp::send_text(&chat, &text) });
                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |this, cx| {
                        match res {
                            Ok(()) => alert::ring(&this.config.sound_done, false),
                            Err(e) => this.voice.error = Some((format!("WhatsApp {name}: {e}"), Instant::now())),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Smart::WaFiles(chat, _, files) => {
                self.menu = Menu::None;
                if let Some(i) = self.config.favorites.iter().position(|f| f.0 == chat) {
                    self.throw_to(Target::Chat(i), files, cx);
                }
            }
            Smart::Phone(p) => {
                self.menu = Menu::None;
                if let Some(p) = p {
                    self.throw_to(Target::Phone, vec![p], cx);
                } else {
                    let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Send".into()) });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = rx.await {
                            let _ = this.update(cx, |this, cx| this.throw_to(Target::Phone, paths, cx));
                        }
                    })
                    .detach();
                }
            }
            Smart::WaPick(chat, _) => {
                self.menu = Menu::None;
                let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Send".into()) });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = rx.await {
                        let _ = this.update(cx, |this, cx| {
                            if let Some(i) = this.config.favorites.iter().position(|f| f.0 == chat) {
                                this.throw_to(Target::Chat(i), paths, cx);
                            }
                        });
                    }
                })
                .detach();
            }
        }
        let _ = window;
        cx.notify();
    }

    /// Adds a picture or file to what the flow sends (None: ask which).
    fn run_smart_add(&mut self, p: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(p) = p {
            if let Some(f) = &mut self.flow {
                f.files.push(p);
            }
            self.sel = 0;
            return cx.notify();
        }
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Add".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(f) = &mut this.flow {
                        f.files.extend(paths);
                    }
                    this.menu = Menu::Palette;
                    this.sel = 0;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Height of the WhatsApp part of Settings (it grows with favorites and results).
    fn wa_height(&self) -> f32 {
        let mut h = 9.0 + SET_H;
        if self.wa_qr.is_some() && !self.wa_paired {
            h += QR_BOX + 6.0;
        }
        if self.wa_note.is_some() {
            h += 20.0;
        }
        if self.wa_paired {
            h += 36.0 * self.config.favorites.len() as f32 + 34.0;
            if self.wa_query.is_some() {
                h += 34.0 * self.wa_results.len().min(6) as f32 + 4.0;
            }
        }
        h
    }

    fn set_tunnel(&mut self, on: bool) {
        self.tunnel = None;
        self.tunnel_qr = None;
        self.tunnel_err = None;
        if !on {
            return;
        }
        match remote::Tunnel::start() {
            Ok(t) => self.tunnel = Some(t),
            Err(e) => self.tunnel_err = Some(e),
        }
    }

    /// cloudflared prints its address a few seconds after start: the QR follows it.
    fn poll_tunnel(&mut self) -> bool {
        let (Some(t), Some(srv)) = (&self.tunnel, &self.remote) else { return false };
        let Some(base) = t.url() else { return false };
        // With the relay, the phone keeps one address forever; it forwards to this tunnel.
        let base = remote::relay_url().unwrap_or(base);
        let url = format!("{base}/#{}", srv.token);
        if self.tunnel_qr.as_ref().is_some_and(|q| q.2 == url) {
            return false;
        }
        if let Ok(code) = qrcode::QrCode::new(url.as_bytes()) {
            let w = code.width();
            let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
            self.tunnel_qr = Some((w, dark, url));
            return true;
        }
        false
    }

    fn set_remote(&mut self, on: bool) {
        self.remote = None;
        self.remote_qr = None;
        self.remote_err = None;
        if !on {
            return;
        }
        match remote::Server::start() {
            Ok(srv) => {
                if let Some(url) = srv.url() {
                    if let Ok(code) = qrcode::QrCode::new(url.as_bytes()) {
                        let w = code.width();
                        let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
                        self.remote_qr = Some((w, dark, url));
                    }
                } else {
                    self.remote_err = Some("No Wi-Fi or Tailscale address".into());
                }
                self.remote = Some(srv);
            }
            Err(e) => self.remote_err = Some(format!("Port {} busy ({})", remote::PORT, e.kind())),
        }
    }

    /// Hands the remote server the current list of terminals (cheap Arc clones).
    fn sync_remote(&self, cx: &App) {
        let Some(srv) = &self.remote else { return };
        let panes: Vec<remote::Pane> = self
            .ordered()
            .into_iter()
            .filter_map(|id| {
                let s = self.session(id)?;
                let v = s.term()?;
                Some(remote::Pane {
                    id,
                    title: s.title(cx).to_string(),
                    agent: s.agent.map(|a| AGENTS[a].name.to_string()).unwrap_or_default(),
                    busy: s.was_busy,
                    attention: s.attention,
                    handle: v.read(cx).remote(),
                })
            })
            .collect();
        if let Ok(mut r) = srv.registry.lock() {
            *r = panes;
        }
    }

    /// Hands the panes (and where they sit) to team mode; applies renames it asked for.
    fn sync_team(&mut self, cx: &mut Context<Self>) {
        for (id, text) in std::mem::take(&mut self.role_say) {
            if let Some(v) = self.session(id).and_then(|s| s.term()) {
                let h = v.read(cx).remote();
                h.paste(&text);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(150));
                    h.write(b"\r".to_vec());
                });
            }
        }
        let renames = self.team.lock().map(|mut r| std::mem::take(&mut r.renames)).unwrap_or_default();
        let (talks, outs) = self.team.lock().map(|mut r| (std::mem::take(&mut r.talks), std::mem::take(&mut r.outputs))).unwrap_or_default();
        let posted = self.team.lock().map(|mut r| std::mem::take(&mut r.posted)).unwrap_or_default();
        let now = Instant::now();
        self.talks.retain(|t| t.3 > now || now.duration_since(t.3) < Duration::from_secs(3));
        if !talks.is_empty() {
            self.talks.extend(talks.into_iter().map(|(a, b, k)| (a, b, k, now)));
            cx.notify();
        }
        self.board_channels();
        // A post travels to the channel's node, then from it to each one who hears it
        // (no node on this board: straight from the one who wrote to the others).
        let wi = self.cur_ws().filter(|&w| self.workspaces[w].board.on);
        for (from, group, heard) in posted {
            match wi.and_then(|w| self.board_chan_id(w, &group)) {
                Some(ch) => {
                    self.talks.push((from, ch, 1, now));
                    let later = now + Duration::from_millis(1250);
                    self.talks.extend(heard.iter().filter(|&&t| t != from).map(|&t| (ch, t, 1, later)));
                }
                None => self.talks.extend(heard.iter().filter(|&&t| t != from).map(|&t| (from, t, 1, now))),
            }
            cx.notify();
        }
        self.pending_out.extend(outs);
        if !self.pending_out.is_empty() {
            // A posted file lands under the pane that made it, once its canvas is on screen.
            let ready = self.cur_ws().filter(|&wi| self.workspaces[wi].board.on);
            let mut keep = vec![];
            for (pid, f) in std::mem::take(&mut self.pending_out) {
                let path = PathBuf::from(shellexpand_home(&f));
                if !path.exists() {
                    continue;
                }
                let here = ready.is_some_and(|wi| self.workspaces[wi].floats.iter().any(|fl| fl.id == pid));
                let dup = ready.is_some_and(|wi| self.workspaces[wi].board.items.iter().any(|it| matches!(&it.kind, CKind::Image(p) | CKind::Video(p, _) if *p == path)));
                if here && !dup {
                    self.board_add(board_kind(&path), Some(pid), None, cx);
                } else if !here && self.sessions.iter().any(|s| s.id == pid) {
                    keep.push((pid, f));
                }
            }
            self.pending_out = keep;
        }
        for (id, name) in renames {
            self.set_name(id, Some(name.into()));
            cx.notify();
        }
        let cur = self.cur_ws();
        let floats: Vec<(u64, Bounds<Pixels>)> = cur.map(|w| self.workspaces[w].floats.iter().filter(|f| !f.minimized).map(|f| (f.id, f.b)).collect()).unwrap_or_default();
        let rect = |b: Bounds<Pixels>| Some((f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)));
        let panes: Vec<crate::team::Pane> = self
            .sessions
            .iter()
            .filter_map(|s| {
                let v = s.term()?;
                let tv = v.read(cx);
                let tiled = self.pane_rects.iter().find(|p| p.0 == s.id).map(|p| p.1);
                let float = floats.iter().find(|p| p.0 == s.id).map(|p| p.1);
                let ws = self.ws_idx(s.ws).map(|w| &self.workspaces[w]);
                Some(crate::team::Pane {
                    id: s.id,
                    name: s.title(cx).to_string(),
                    agent: s.agent.map(|a| AGENTS[a].name.to_string()).unwrap_or_default(),
                    busy: s.was_busy,
                    cwd: { let c = tv.live_cwd(); c.strip_prefix(home()).map(|r| format!("~/{}", r.display()).trim_end_matches('/').to_string()).unwrap_or_else(|_| c.display().to_string()) },
                    shell_pid: tv.shell_pid(),
                    rect: tiled.or(float).and_then(rect),
                    floating: tiled.is_none() && float.is_some(),
                    workspace: ws.map(|w| w.label.clone().map(|l| l.to_string()).unwrap_or_else(|| short(&w.path).to_string())).unwrap_or_default(),
                    role: s.role.clone().unwrap_or_default(),
                    cables: ws.map(|w| w.board.links.iter().filter_map(|l| if l.0 == s.id && l.1 < ITEM_BASE { Some(l.1) } else if l.1 == s.id && l.0 < ITEM_BASE { Some(l.0) } else { None }).collect()).unwrap_or_default(),
                    handle: tv.remote(),
                })
            })
            .collect();
        if let Ok(mut r) = self.team.lock() {
            r.panes = panes;
        }
    }

    /// Agents in the panes you can see, in reading order (left to right, top to
    /// bottom), then the floating ones. Two Claudes side by side = two chips.
    fn dock_chips(&self, cx: &App) -> Vec<Chip> {
        let mut rects: Vec<(u64, Bounds<Pixels>)> = self.pane_rects.clone();
        rects.sort_by(|a, b| {
            let k = |r: &Bounds<Pixels>| (f32::from(r.origin.x).round() as i32, f32::from(r.origin.y).round() as i32);
            k(&a.1).cmp(&k(&b.1))
        });
        let mut ids: Vec<u64> = rects.into_iter().map(|p| p.0).collect();
        if let Some(w) = self.cur_ws() {
            ids.extend(self.workspaces[w].floats.iter().filter(|f| !f.minimized).map(|f| f.id));
        }
        ids.into_iter()
            .filter_map(|id| {
                let v = self.session(id)?.term()?;
                let src = v.read(cx).foreground().and_then(|(a, e)| source_of(&a, &e))?;
                Some(Chip { pane: id, src })
            })
            .collect()
    }

    /// Each account once, however many panes use it.
    fn usage_sources(&self) -> Vec<Source> {
        let mut out: Vec<Source> = vec![];
        for c in &self.chips {
            if !out.contains(&c.src) {
                out.push(c.src.clone());
            }
        }
        out
    }

    /// Every pane on screen (tiled, then floating) and whether it's `lit`.
    fn layout_map(&self, lit: u64) -> Vec<(Bounds<Pixels>, bool)> {
        let mut v: Vec<(Bounds<Pixels>, bool)> = self.pane_rects.iter().map(|p| (p.1, p.0 == lit)).collect();
        if let Some(w) = self.cur_ws() {
            v.extend(self.workspaces[w].floats.iter().filter(|f| !f.minimized).map(|f| (f.b, f.id == lit)));
        }
        v
    }

    fn card_for(&self, src: &Source) -> Option<&Card> {
        self.usage.iter().find(|c| &c.src == src)
    }

    fn refresh_usage(&mut self, cx: &mut Context<Self>) {
        if self.usage_loading {
            return;
        }
        self.usage_loading = true;
        self.usage_at = Some(Instant::now());
        let keys = self.usage_sources();
        self.usage_keys = keys.clone();
        let task = cx.background_executor().spawn(async move {
            keys.into_iter()
                .map(|src| {
                    let meter = match AGENTS[src.agent].cmd {
                        "claude" => Meter::Claude(usage::compute(&src.dir), usage::claude_limits(&src.dir)),
                        "codex" => Meter::Codex(usage::compute_codex(&src.dir)),
                        _ => Meter::Nothing,
                    };
                    Card { src, meter }
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let cards = task.await;
            let _ = this.update(cx, |this, cx| {
                this.usage = cards;
                this.usage_loading = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn run(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::ToggleMenu(m) => return self.toggle_menu(m, cx),
            Action::Agent(a) if has_accounts(a) && installed(AGENTS[a].cmd) => {
                // Pick the login first (works from the dock's + and the top +).
                self.accounts_low = self.menu == Menu::Agents;
                self.accounts = accounts_of(a);
                self.menu = Menu::Accounts(a);
                self.menu_at = Instant::now();
                return cx.notify();
            }
            Action::RevealDownload(i) => {
                web::reveal_download(i);
                self.menu = Menu::None;
                return cx.notify();
            }
            Action::ClearDownloads => {
                web::clear_downloads();
                self.menu = Menu::None;
                return cx.notify();
            }
            Action::Bell => {
                // Jump to the next session that finished while you were elsewhere.
                if let Some(id) = self.sessions.iter().find(|s| s.attention).map(|s| s.id) {
                    self.select(id, window, cx);
                }
                return;
            }
            Action::Dock(a) => {
                // Jump to this agent's session (cycling), or start one.
                let o = self.ordered();
                let mine: Vec<u64> = o.iter().copied().filter(|&id| self.session(id).is_some_and(|s| s.agent == Some(a))).collect();
                let cur = o.iter().position(|&x| x == self.active).unwrap_or(0);
                let next = mine.iter().find(|&&id| o.iter().position(|&x| x == id).unwrap_or(0) > cur).or(mine.first());
                match next {
                    Some(&id) => self.select(id, window, cx),
                    None => self.launch_agent(a, None, window, cx),
                }
                return;
            }
            Action::EditLabel => {
                self.label_editing = true;
                return cx.notify();
            }
            Action::Worktree => {
                if git_root(&self.active_cwd(cx)).is_some() {
                    self.worktree = !self.worktree;
                }
                return cx.notify();
            }
            Action::Usage(i, on) => {
                // Leaving one chip for its neighbour must not blank the card in between.
                if on {
                    self.usage_chip = Some(i);
                } else if self.usage_chip == Some(i) {
                    self.usage_chip = None;
                }
                return cx.notify();
            }
            Action::Smart(i) => return self.run_smart(i, window, cx),
            Action::Focus(id) => {
                self.menu = Menu::None;
                return self.select(id, window, cx);
            }
            Action::RefreshUsage => return self.refresh_usage(cx),
            Action::CopyCount(d) => {
                self.config.copy_messages = (self.config.copy_messages as i32 + d).clamp(1, 200) as usize;
                self.config.save();
                return cx.notify();
            }
            Action::Rebind(i) => {
                self.rebinding = if self.rebinding == Some(i) { None } else { Some(i) };
                return cx.notify();
            }
            Action::IssueSave => {
                self.issue_save(cx);
                return cx.notify();
            }
            Action::IssueDone(i) => {
                let mut all = issues::load();
                if let Some(it) = all.get_mut(i) {
                    it.done = !it.done;
                }
                issues::save(&all);
                return cx.notify();
            }
            Action::ResetBinds => {
                keys::reset_all();
                self.rebinding = None;
                return cx.notify();
            }
            Action::FontSize(d) => {
                self.config.font_size = (self.config.font_size + d as f32).clamp(9.0, 24.0);
                self.config.save();
                let size = self.config.font_size;
                for s in &self.sessions {
                    if let Some(v) = s.term() {
                        v.update(cx, |v, cx| {
                            v.set_font_size(size);
                            cx.notify();
                        });
                    }
                }
                return cx.notify();
            }
            Action::MicHold(h) => {
                self.config.mic_hold = h;
                self.config.save();
                return cx.notify();
            }
            Action::DockItem(k) => {
                let c = &mut self.config;
                match k {
                    0 => c.dock_bug = !c.dock_bug,
                    1 => c.dock_mic = !c.dock_mic,
                    _ => c.dock_agents = !c.dock_agents,
                }
                if !self.config.dock_agents {
                    self.usage_chip = None;
                }
                self.config.save();
                return cx.notify();
            }
            Action::Notify(n) => {
                self.config.notify = n;
                self.config.save();
                return cx.notify();
            }
            Action::TabsTop(t) => {
                self.config.tabs_top = t;
                self.config.save();
                // Switching shows the tabs, wherever they go.
                if !self.sidebar_open {
                    self.toggle_sidebar(cx);
                }
                return cx.notify();
            }
            Action::Backdrop(b) => {
                if b == "photo" && !std::path::Path::new(&self.config.photo).is_file() {
                    return self.run(Action::PickPhoto, window, cx);
                }
                self.config.backdrop = b.to_string();
                self.config.save();
                theme::set_mode(theme::mode_of(b));
                return cx.notify();
            }
            Action::PickPhoto => {
                let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Use as background".into()) });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = rx.await {
                        if let Some(p) = paths.into_iter().find(|p| is_image(p)) {
                            let _ = this.update(cx, |this, cx| {
                                this.config.photo = p.to_string_lossy().to_string();
                                this.config.backdrop = "photo".into();
                                this.config.save();
                                theme::set_mode(3);
                                cx.notify();
                            });
                        }
                    }
                })
                .detach();
                return;
            }
            Action::ChanOpen(gi) => {
                let name = self.team.lock().ok().and_then(|r| r.groups.get(gi).map(|g| g.name.clone()));
                let Some(name) = name else { return };
                if self.menu == Menu::Channel && self.chan == name {
                    self.menu = Menu::None;
                } else {
                    if self.chan != name {
                        self.chat_buf.clear();
                        self.chat_files.clear();
                        self.chat_thread = None;
                    }
                    self.commit_chat_edit();
                    self.chat_add = false;
                    self.chat_del = false;
                    self.chan = name;
                    self.menu = Menu::Channel;
                    self.menu_at = Instant::now();
                    self.chat_len.set(usize::MAX);
                    let n = self.chan.clone();
                    self.mark_channel_read(&n);
                }
                return cx.notify();
            }
            Action::ChanEdit(name) => {
                self.commit_chat_edit();
                let cur = self.team.lock().ok().and_then(|r| {
                    let g = r.groups.iter().find(|g| g.name == self.chan)?;
                    Some(if name { g.name.clone() } else { g.topic.clone() })
                });
                self.chat_edit_buf = cur.unwrap_or_default();
                self.chat_edit = Some(name);
                self.edit_fresh = true;
                self.chat_add = true;
                self.chat_del = false;
                return cx.notify();
            }
            Action::Pill(k) => return self.pill_action(k, window, cx),
            Action::ChanGrab(resize) => {
                let b = self.chan_rect.or(self.last_chan_bounds).unwrap_or_default();
                self.chan_drag = Some((resize, mouse_on_screen(), b));
                self.chan_dragged = false;
                self.chat_focus = true;
                // Follow the mouse straight from the system until the button is let go: the
                // glass window's own events stop once the cursor leaves it.
                cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(12)).await;
                    let go = this.update(cx, |this, cx| {
                        if this.chan_drag.is_none() || !crate::glass::mouse_down() {
                            this.chan_drag = None;
                            cx.notify();
                            return false;
                        }
                        this.chan_drag_step(cx);
                        true
                    });
                    if !matches!(go, Ok(true)) {
                        break;
                    }
                })
                .detach();
                return;
            }
            Action::ChanDragMove => {
                return;
            }
            Action::ChanDragEnd => {
                return;
            }
            Action::ChanFocus => {
                self.chat_focus = true;
                return;
            }
            Action::MiniChan(i) => {
                let name = self.team.lock().ok().and_then(|r| r.groups.get(i).map(|g| g.name.clone()));
                if let Some(name) = name {
                    if self.chan != name {
                        self.chat_buf.clear();
                        self.chat_files.clear();
                        self.chat_thread = None;
                        self.chat_add = false;
                        self.chat_edit = None;
                    }
                    self.chan = name;
                    self.chat_len.set(usize::MAX);
                }
                return cx.notify();
            }
            Action::ChanPopOut => {
                if let Some(h) = self.chat_win {
                    let _ = h.update(cx, |_, w, _| w.activate_window());
                    return;
                }
                // Starts where the panel was, in screen coords.
                let wb = window.bounds();
                let r = self.chan_rect.or(self.last_chan_bounds).unwrap_or_else(|| Bounds::new(point(px(300.), px(60.)), gpui::size(px(460.), px(620.))));
                let at = Bounds::new(point(wb.origin.x + r.origin.x, wb.origin.y + r.origin.y), gpui::size(r.size.width.max(px(380.)), r.size.height.max(px(480.))));
                self.menu = Menu::None;
                let me = cx.entity().downgrade();
                let main = window.window_handle();
                cx.defer(move |cx| {
                    let h = crate::menubar::open_window(me.clone(), main, at, cx);
                    if let Some(v) = me.upgrade() {
                        v.update(cx, |v, cx| {
                            v.chat_win = h;
                            v.chat_stick.set(10);
                            cx.notify();
                        });
                    }
                    // The click that opened it ends on the main window and would pull that
                    // back on top; bring the new one forward after it.
                    if let Some(h) = h {
                        cx.spawn(async move |cx| {
                            cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
                            let _ = cx.update(|cx| h.update(cx, |_, w, _| w.activate_window()));
                        })
                        .detach();
                    }
                });
                return cx.notify();
            }
            Action::MiniClose => {
                crate::menubar::hide();
                self.mini_on = false;
                self.mini_shut = Instant::now();
                return cx.notify();
            }
            Action::ChanDock => {
                self.chan_rect = None;
                self.chat_focus = true;
                return cx.notify();
            }
            Action::ChanAddPick => {
                // The press that dragged the window isn't a tap on the header.
                if std::mem::take(&mut self.chan_dragged) {
                    return;
                }
                self.chat_add = !(self.chat_add || self.chat_edit.is_some());
                self.commit_chat_edit();
                self.chat_del = false;
                return cx.notify();
            }
            Action::ChanAddPane(id) => {
                crate::team::add_member(&self.team, &self.chan, id, true);
                return cx.notify();
            }
            Action::ChanNewAgent(a) => {
                let chan = self.chan.clone();
                let n = self.team.lock().ok().and_then(|r| r.groups.iter().find(|g| g.name == chan).map(|g| g.members.len())).unwrap_or(0) + 1;
                let prompt = crate::team::join_prompt(&self.team, &chan);
                if let Some(id) = self.launch_agent_with(a, None, Some(prompt), window, cx) {
                    self.set_name(id, Some(format!("{chan}-{n}").into()));
                    // It's told by its first message; no need to type into it.
                    crate::team::add_member(&self.team, &chan, id, false);
                }
                // Keep the channel on screen: the new pane shows up beside it.
                self.chan = chan;
                self.menu = Menu::Channel;
                self.chat_add = false;
                return cx.notify();
            }
            Action::ChanKick(id) => {
                crate::team::remove_member(&self.team, &self.chan, id);
                return cx.notify();
            }
            Action::ChanDelete => {
                if !self.chat_del {
                    self.chat_del = true;
                    return cx.notify();
                }
                crate::team::delete(&self.team, &self.chan);
                self.chat_del = false;
                self.menu = Menu::None;
                return cx.notify();
            }
            Action::PalSel(i) => {
                // Only the highlight moves: falling through would close the palette under the mouse.
                if self.sel != i {
                    self.sel = i;
                    cx.notify();
                }
                return;
            }
            Action::ChanCreate => {
                let name = crate::team::create(&self.team, "new-channel");
                self.chan = name;
                self.chat_buf.clear();
                self.chat_files.clear();
                self.chat_thread = None;
                self.menu = Menu::Channel;
                self.menu_at = Instant::now();
                self.chat_len.set(usize::MAX);
                self.chat_add = false;
                self.chat_del = false;
                let a = Action::ChanEdit(true);
                return self.run(a, window, cx);
            }
            Action::ChanThread(t) => {
                self.chat_thread = t;
                self.chat_react = None;
                self.chat_len.set(usize::MAX);
                return cx.notify();
            }
            Action::ChanReact(id, e) => {
                let _ = crate::team::react(&self.team, &self.chan, id, e, "you");
                self.chat_react = None;
                return cx.notify();
            }
            Action::ChanReactPick(id) => {
                self.chat_react = if self.chat_react == Some(id) { None } else { Some(id) };
                return cx.notify();
            }
            Action::ChanEmoji(e) => {
                self.chat_buf.push_str(e);
                self.chat_emoji = false;
                return cx.notify();
            }
            Action::ChanEmojiRow => {
                self.chat_emoji = !self.chat_emoji;
                return cx.notify();
            }
            Action::ChanAttach => {
                let mini = self.mini_on;
                if mini {
                    crate::menubar::hold(true);
                }
                let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
                cx.spawn(async move |this, cx| {
                    let picked = rx.await;
                    let _ = this.update(cx, |this, cx| {
                        if let Ok(Ok(Some(paths))) = picked {
                            for p in paths {
                                let p = p.to_string_lossy().to_string();
                                if !this.chat_files.contains(&p) {
                                    this.chat_files.push(p);
                                }
                            }
                        }
                        // Back to the mini chat, keyboard and all.
                        if mini {
                            crate::menubar::hold(false);
                            if this.mini_on {
                                crate::menubar::show();
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
            Action::ChanUnattach(i) => {
                if i < self.chat_files.len() {
                    self.chat_files.remove(i);
                }
                return cx.notify();
            }
            Action::ChanMention(i) => {
                if let Some(h) = self.chat_suggestions().get(i).map(|h| h.0.clone()) {
                    let cut = self.chat_buf.rfind('@').unwrap_or(self.chat_buf.len());
                    self.chat_buf.truncate(cut);
                    self.chat_buf.push_str(&format!("@{h} "));
                }
                return cx.notify();
            }
            Action::ChanSend => {
                self.chat_send();
                return cx.notify();
            }
            Action::ChanFile(id, i) => {
                let f = self.team.lock().ok().and_then(|r| {
                    let g = r.groups.iter().find(|g| g.name == self.chan)?;
                    g.log.iter().find(|m| m.id == id)?.files.get(i).cloned()
                });
                if let Some(f) = f {
                    let _ = std::process::Command::new("/usr/bin/open").arg(f).spawn();
                }
                return;
            }
            Action::Sound(ask, name) => {
                if ask { self.config.sound_ask = name.into() } else { self.config.sound_done = name.into() }
                self.config.save();
                alert::play(name);
                return cx.notify();
            }
            Action::Remote(on) => {
                self.config.remote = on;
                if !on {
                    self.config.tunnel = false;
                    self.set_tunnel(false);
                }
                self.config.save();
                self.set_remote(on);
                self.sync_remote(cx);
                return cx.notify();
            }
            Action::Tunnel(on) => {
                self.config.tunnel = on;
                if on && self.remote.is_none() {
                    self.config.remote = true;
                    self.set_remote(true);
                    self.sync_remote(cx);
                }
                self.config.save();
                self.set_tunnel(on);
                return cx.notify();
            }
            Action::RemoteReset => {
                remote::reset_token();
                self.set_remote(true);
                self.sync_remote(cx);
                return cx.notify();
            }
            Action::WaPair if whatsapp::wacli().is_some() => {
                // Built in: Velvet links as a device of its own. A QR code shows up here,
                // the phone scans it (WhatsApp › Linked devices), done.
                self.wa_watch += 1;
                let gen = self.wa_watch;
                self.wa_note = Some(("Starting…".into(), false));
                let state = std::sync::Arc::new(std::sync::Mutex::new(whatsapp::Link::default()));
                whatsapp::link(state.clone());
                cx.spawn(async move |this, cx| {
                    let mut shown = String::new();
                    loop {
                        cx.background_executor().timer(Duration::from_millis(300)).await;
                        let l = state.lock().map(|l| l.clone()).unwrap_or_default();
                        let alive = this
                            .update(cx, |this, cx| {
                                if this.wa_watch != gen {
                                    return false;
                                }
                                if let Some(e) = &l.error {
                                    this.wa_qr = None;
                                    this.wa_note = Some((e.clone(), true));
                                    cx.notify();
                                    return false;
                                }
                                if l.done {
                                    this.wa_qr = None;
                                    this.wa_paired = true;
                                    this.wa_note = Some(("Connected. Add the people you send to most".into(), false));
                                    cx.notify();
                                    return false;
                                }
                                if let Some(q) = l.qr.as_ref().filter(|q| **q != shown) {
                                    shown = q.clone();
                                    if let Ok(code) = qrcode::QrCode::new(q.as_bytes()) {
                                        let w = code.width();
                                        let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
                                        this.wa_qr = Some((w, dark));
                                        this.wa_note = Some(("On your phone: WhatsApp › Linked devices › Link a device".into(), false));
                                        cx.notify();
                                    }
                                }
                                true
                            })
                            .unwrap_or(false);
                        if !alive {
                            return;
                        }
                    }
                })
                .detach();
                return cx.notify();
            }
            Action::WaPair => {
                // Opens LocalWhatsAppMCP and waits for its pairing code to land on the
                // clipboard (its Copy button), then pairs on its own. No pasting.
                let _ = std::process::Command::new("open").args(["-a", "LocalWhatsAppMCP"]).spawn();
                self.wa_watch += 1;
                let gen = self.wa_watch;
                let before = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                self.wa_note = Some(("In LocalWhatsAppMCP, make a pairing code and copy it".into(), false));
                cx.spawn(async move |this, cx| {
                    // Up to 5 minutes. A code already on the clipboard counts too.
                    let mut first = true;
                    for _ in 0..600 {
                        if !first {
                            cx.background_executor().timer(Duration::from_millis(500)).await;
                        }
                        let Ok((alive, clip)) = this.update(cx, |this, cx| (this.wa_watch == gen && !this.wa_paired, cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default())) else { return };
                        if !alive {
                            return;
                        }
                        let fresh = first || clip != before;
                        first = false;
                        if !fresh || !whatsapp::looks_like_code(&clip) {
                            continue;
                        }
                        let _ = this.update(cx, |this, cx| {
                            this.wa_note = Some(("Connecting…".into(), false));
                            cx.notify();
                        });
                        let res = cx.background_executor().spawn(async move { whatsapp::pair(&clip) }).await;
                        let _ = this.update(cx, |this, cx| {
                            match res {
                                Ok(()) => {
                                    this.wa_paired = true;
                                    this.wa_note = Some(("Connected. Turn on sending in LocalWhatsAppMCP, then add favorites".into(), false));
                                    // The code is spent; don't leave it on the clipboard.
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
                                }
                                Err(e) => this.wa_note = Some((e, true)),
                            }
                            cx.notify();
                        });
                        return;
                    }
                    let _ = this.update(cx, |this, cx| {
                        if this.wa_watch == gen && !this.wa_paired {
                            this.wa_note = Some(("No code came in. Click Connect to try again".into(), true));
                            cx.notify();
                        }
                    });
                })
                .detach();
                return cx.notify();
            }
            Action::WaForget => {
                whatsapp::forget();
                self.wa_paired = whatsapp::paired();
                self.wa_qr = None;
                self.wa_watch += 1;
                self.wa_query = None;
                self.wa_note = None;
                return cx.notify();
            }
            Action::WaSearch => {
                self.wa_query = Some(String::new());
                self.wa_results.clear();
                self.wa_search(cx);
                return cx.notify();
            }
            Action::WaAdd(i) => {
                if let Some(c) = self.wa_results.get(i).cloned() {
                    if !self.config.favorites.iter().any(|f| f.0 == c.id) {
                        self.config.favorites.push((c.id, c.name));
                        self.config.save();
                    }
                }
                self.wa_query = None;
                self.wa_results.clear();
                return cx.notify();
            }
            Action::WaRemove(i) => {
                if i < self.config.favorites.len() {
                    self.config.favorites.remove(i);
                    self.config.save();
                }
                return cx.notify();
            }
            Action::VoiceDown => return self.voice_down(cx),
            Action::VoiceUp => {
                self.voice_up(cx);
                if let Some(v) = self.session(self.active).and_then(|s| s.term()) {
                    v.read(cx).focus(window);
                }
                return;
            }
            Action::Voice => {
                self.menu = Menu::None;
                self.toggle_voice(cx);
                if let Some(v) = self.session(self.active).and_then(|s| s.term()) {
                    v.read(cx).focus(window);
                }
                return;
            }
            _ => {}
        }
        self.menu = Menu::None;
        self.label_editing = false;
        match action {
            Action::NewTerminal => {
                let id = self.spawn_term(self.active_cwd(cx), None, window, cx);
                self.place(id, None, window, cx);
                // Safari's ⌘T: the new tab waits in the address field, ready to type.
                if self.config.tabs_top && self.cur_ws().is_some_and(|w| self.workspaces[w].browse.is_none()) {
                    if !self.sidebar_open {
                        self.top_peek = true;
                        self.peek_at = Instant::now();
                    }
                    self.start_addr_edit(cx);
                    self.fresh_tab = Some(id);
                }
            }
            Action::Split(dir) => {
                let id = self.spawn_term(self.active_cwd(cx), None, window, cx);
                self.place(id, Some(dir), window, cx);
            }
            Action::NewWorkspace => {
                let id = self.spawn_term(home(), None, window, cx);
                self.new_workspace(home(), None, id, window, cx);
            }
            Action::AddProject => {
                let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Add".into()) });
                let win = window.window_handle();
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = rx.await {
                        if let Some(p) = paths.into_iter().next().map(canon) {
                            let _ = win.update(cx, |_, window, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    if !this.saved.iter().any(|s| s.path == p) {
                                        this.saved.insert(0, Saved { name: short(&p), path: p.clone() });
                                    }
                                    this.open_project(p, window, cx);
                                });
                            });
                        }
                    }
                })
                .detach();
            }
            Action::Agent(a) => self.launch_agent(a, None, window, cx),
            Action::AgentAs(a, i) => {
                let dir = self.accounts.get(i).map(|x| x.dir.clone());
                self.launch_agent(a, dir, window, cx);
            }
            Action::AddAccount(a) => {
                let h = home();
                let (nest, pre) = if AGENTS[a].cmd == "codex" { (h.join(".codex-contas"), "codex") } else { (h.join(".claude-contas"), "conta") };
                let mut n = self.accounts.len() + 1;
                while nest.join(format!("{pre}{n}")).exists() {
                    n += 1;
                }
                let dir = nest.join(format!("{pre}{n}"));
                let _ = std::fs::create_dir_all(&dir);
                self.label = format!("Login · {}", AGENTS[a].name);
                self.launch_agent(a, Some(dir), window, cx);
            }
            Action::Project(i) => {
                let p = self.saved[i].path.clone();
                self.open_project(p, window, cx);
            }
            Action::Template(t) => {
                let dir = projects_dir();
                let base = self.take_label().map(|l| slug(&l)).filter(|s| !s.is_empty()).unwrap_or_else(|| "novo-projeto".into());
                let mut name = base.clone();
                let mut n = 2;
                while dir.join(&name).exists() {
                    name = format!("{base}-{n}");
                    n += 1;
                }
                let cmd = TEMPLATES[t].cmd.replace("{}", &sh_quote(&name));
                let id = self.spawn_term(dir.clone(), Some(cmd), window, cx);
                self.set_name(id, Some(format!("{} · {}", TEMPLATES[t].name, name).into()));
                self.new_workspace(dir.join(&name), Some(name.into()), id, window, cx);
            }
            Action::Host(h) => {
                if let Some(host) = self.hosts.get(h).cloned() {
                    let id = self.spawn_term(home(), Some(format!("ssh {}", sh_quote(&host))), window, cx);
                    self.set_name(id, Some(host.into()));
                    self.place(id, None, window, cx);
                }
            }
            Action::Browser => self.open_browser(window, cx),
            Action::Editor => {
                let editor = std::env::var("EDITOR").ok().filter(|e| !e.is_empty()).unwrap_or_else(|| "vim".into());
                let id = self.spawn_term(self.active_cwd(cx), Some(format!("{editor} .")), window, cx);
                self.set_name(id, Some("Editor".into()));
                self.place(id, None, window, cx);
            }
            Action::Restore(id) => self.restore(id, window, cx),
            Action::FocusOnly => self.focus_only(window, cx),
            Action::Canvas => self.toggle_canvas(window, cx),
            Action::Rename => self.start_edit(self.active, EditKind::Name, cx),
            Action::WebNav(dir) => {
                if let Some(Session { kind: Kind::Web(w), .. }) = self.addr_web().and_then(|id| self.session(id)) {
                    match dir {
                        -1 => w.back(),
                        1 => w.forward(),
                        _ => w.reload(),
                    }
                }
                return cx.notify();
            }
            Action::WsIcon(k) => {
                if let (Some(wi), Some(ic)) = (self.cur_ws(), WS_ICONS.get(k)) {
                    self.workspaces[wi].icon = Some(ic.to_string());
                }
                return cx.notify();
            }
            Action::RenameWs => {
                self.menu = Menu::None;
                if let Some(wi) = self.cur_ws() {
                    let id = self.workspaces[wi].id;
                    self.start_edit(id, EditKind::Ws, cx);
                }
            }
            Action::Float => {
                if self.pane_rects.iter().any(|p| p.0 == self.active) {
                    self.detach(self.active, None);
                } else {
                    self.dock_back(self.active, window, cx);
                }
            }
            Action::Zoom => self.toggle_zoom(self.active, cx),
            Action::Browse => {
                let cur = self.cur_ws();
                let web = cur
                    .and_then(|w| self.workspaces[w].browse.as_ref().map(|b| b.0))
                    .or_else(|| self.session(self.active).filter(|s| matches!(s.kind, Kind::Web(_))).map(|s| s.id))
                    .or_else(|| cur.and_then(|w| self.workspaces[w].layout.as_ref().and_then(|l| {
                        let mut v = vec![];
                        l.leaves(&mut v);
                        v.into_iter().find(|&id| self.session(id).is_some_and(|s| matches!(s.kind, Kind::Web(_))))
                    })));
                if let Some(web) = web {
                    return self.toggle_browse(web, window, cx);
                }
            }
            Action::ToggleSidebar => self.toggle_sidebar(cx),
            Action::Next => self.cycle(1, window, cx),
            Action::Prev => self.cycle(-1, window, cx),
            Action::Close => self.close(self.active, window, cx),
            Action::Clear => {
                if let Some(v) = self.session(self.active).and_then(|s| s.term()) {
                    v.read(cx).write(b"\x0c".to_vec());
                }
            }
            Action::Copy => self.copy_output(self.active, cx),
            Action::Fullscreen => window.toggle_fullscreen(),
            Action::FixStorage => {
                self.menu = Menu::None;
                let home = std::env::var("HOME").unwrap_or_default();
                // Mole (mole.fit): the menu with clean / analyze / uninstall / purge. Installs with brew if missing.
                let cmd = "export PATH=\"/opt/homebrew/bin:/usr/local/bin:$PATH\"; command -v mo >/dev/null || brew install mole; mo".to_string();
                let id = self.spawn_term(std::path::PathBuf::from(home), Some(cmd), window, cx);
                if let Some(i) = self.idx(id) {
                    self.sessions[i].name = Some("Disk space".into());
                }
                self.place(id, None, window, cx);
                cx.notify();
            }
            Action::Attach => self.pick_files(self.active, window, cx),
            Action::Shots => {
                if let Some(i) = self.idx(self.active) {
                    self.sessions[i].strip = !self.sessions[i].strip;
                }
            }
            Action::Grid => self.arrange_grid(cx),
            Action::RenameId(id) => {
                self.select(id, window, cx);
                return self.start_edit(id, EditKind::Name, cx);
            }
            Action::CloseId(id) => return self.close(id, window, cx),
            Action::FloatId(id) => {
                self.select(id, window, cx);
                if self.pane_rects.iter().any(|p| p.0 == id) || self.session(id).is_some_and(|s| self.ws_idx(s.ws).is_some_and(|w| self.workspaces[w].layout.as_ref().is_some_and(|l| l.contains(id)))) {
                    self.detach(id, None);
                } else {
                    self.dock_back(id, window, cx);
                }
            }
            Action::Place(id, dir, after) => {
                let t = self.menu_target.take();
                self.move_session(id, t, dir, after, window, cx);
            }
            _ => {}
        }
        if let Some(v) = self.session(self.active).and_then(|s| s.term()) {
            v.read(cx).focus(window);
        }
        cx.notify();
    }

    /// A project opens in its own workspace (or jumps to it if it's already open).
    fn open_project(&mut self, p: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let p = canon(p);
        if let Some(w) = self.workspaces.iter().find(|w| w.path == p) {
            if let Some(&id) = w.order().first() {
                return self.select(id, window, cx);
            }
        }
        let id = self.spawn_term(p.clone(), None, window, cx);
        self.new_workspace(p, None, id, window, cx);
    }

    /// The copy button: the last N messages of the Claude conversation in this pane
    /// (N in settings), or what's on screen when it isn't a Claude session.
    fn copy_output(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(v) = self.session(id).and_then(|s| s.term()) {
            let v = v.read(cx);
            let since = std::time::SystemTime::now() - v.started.elapsed();
            let text = transcript::latest(&v.live_cwd(), since)
                .and_then(|f| transcript::last_messages(&f, self.config.copy_messages))
                .unwrap_or_else(|| v.visible_text());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.copied_at = Some(Instant::now());
        }
    }

    // ---------- keyboard ----------

    /// Text fields and menus own the keyboard while active (before the terminal sees it).
    fn capture_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let typed = ks.key_char.as_deref().filter(|c| !ks.modifiers.control && !ks.modifiers.platform && !c.chars().any(|c| c.is_control()));
        if let Some(i) = self.rebinding {
            let bare = !(ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt);
            match ks.key.as_str() {
                "escape" if bare => self.rebinding = None,
                "backspace" | "delete" if bare => {
                    keys::set(i, "");
                    self.rebinding = None;
                }
                _ => {
                    if let Some(c) = keys::of(ks) {
                        keys::set(i, &c);
                        self.rebinding = None;
                    }
                }
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.menu == Menu::Issues {
            match ks.key.as_str() {
                "escape" => self.menu = Menu::None,
                "enter" if !ks.modifiers.shift => self.issue_save(cx),
                _ => {
                    let mut all = false;
                    if !Self::edit_buf(&mut self.issue_buf, &mut all, ks, typed, cx) && ks.modifiers.platform {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if ks.key == "escape" && self.preview.is_some() {
            self.preview = None;
            cx.stop_propagation();
            return cx.notify();
        }
        if ks.key == "escape" && matches!(self.voice.state, voice::State::Recording { .. }) {
            self.voice.cancel();
            cx.notify();
            cx.stop_propagation();
            return;
        }

        // Esc on the canvas: the pen or the menu goes away first.
        if ks.key == "escape" && self.editing.is_none() {
            if let Some(wi) = self.cur_ws() {
                let bd = &mut self.workspaces[wi].board;
                if bd.on && (bd.pen || bd.eraser || bd.menu.is_some()) {
                    bd.pen = false;
                    bd.eraser = false;
                    bd.menu = None;
                    cx.stop_propagation();
                    return cx.notify();
                }
            }
        }
        if self.editing.is_some() {
            let ghost = self.url_ghost();
            match ks.key.as_str() {
                "escape" => {
                    if self.editing.as_ref().is_some_and(|e| e.2 == EditKind::NewAgent) {
                        if let Some(wi) = self.cur_ws() {
                            self.workspaces[wi].board.ask_at = None;
                        }
                    }
                    // Esc on a fresh ⌘T: you keep the terminal, with the keyboard in it.
                    if self.editing.as_ref().is_some_and(|e| e.0 == ADDR_EDIT) {
                        if let Some(v) = self.fresh_tab.take().and_then(|id| self.session(id)).and_then(|s| s.term()) {
                            v.read(cx).focus(window);
                        }
                    }
                    self.editing = None;
                }
                // Tab or → takes the suggestion and keeps typing.
                "tab" | "right" if ghost.is_some() => {
                    if let Some((_, buf, _)) = self.editing.as_mut() {
                        buf.push_str(&ghost.unwrap());
                    }
                }
                "enter" => {
                    // Enter goes where the suggestion says (x → x.com).
                    if let (Some(g), Some((_, buf, _))) = (ghost, self.editing.as_mut()) {
                        buf.push_str(&g);
                    }
                    self.ghost_off = false;
                    if self.editing.as_ref().is_some_and(|e| e.0 == ADDR_EDIT) {
                        let (_, text, _) = self.editing.take().unwrap();
                        self.addr_go(&text, window, cx);
                        cx.stop_propagation();
                        return cx.notify();
                    }
                    self.commit_edit();
                    if let Some(role) = self.pending_agent.take() {
                        self.board_new_agent(role, window, cx);
                    }
                    if let Some(v) = self.session(self.active).and_then(|s| s.term()) {
                        v.read(cx).focus(window);
                    }
                }
                _ => {
                    self.ghost_off = ks.key == "backspace" || ks.key == "delete";
                    let (_, buf, _) = self.editing.as_mut().unwrap();
                    if !Self::edit_buf(buf, &mut self.edit_fresh, ks, typed, cx) && ks.modifiers.platform {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return cx.notify();
        }

        if self.menu == Menu::None {
            // Shortcuts without ⌘ (⌃ or ⌥) are taken here, before the terminal sees them.
            if !ks.modifiers.platform && self.try_bind(event, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.menu == Menu::Settings && self.wa_query.is_some() {
            let q = self.wa_query.as_mut().unwrap();
            match ks.key.as_str() {
                "escape" => {
                    self.wa_query = None;
                    self.wa_results.clear();
                    cx.stop_propagation();
                    return cx.notify();
                }
                "enter" => {
                    if !self.wa_results.is_empty() {
                        self.run(Action::WaAdd(0), window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {
                    if !Self::edit_buf(q, &mut self.edit_fresh, ks, typed, cx) {
                        return;
                    }
                }
            }
            self.wa_search(cx);
            cx.stop_propagation();
            return cx.notify();
        }
        // A loose channel only takes the keys after you click in it.
        if self.menu == Menu::Channel && self.chan_rect.is_some() && !self.chat_focus {
            return;
        }
        if self.menu == Menu::Channel && self.chat_edit.is_some() {
            match ks.key.as_str() {
                "escape" => self.chat_edit = None,
                "enter" => self.commit_chat_edit(),
                _ => {
                    if !Self::edit_buf(&mut self.chat_edit_buf, &mut self.edit_fresh, ks, typed, cx) {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.menu == Menu::Channel {
            match ks.key.as_str() {
                "escape" if self.chat_add || self.chat_del => {
                    self.chat_add = false;
                    self.chat_del = false;
                }
                "escape" if self.chat_react.is_some() || self.chat_emoji => {
                    self.chat_react = None;
                    self.chat_emoji = false;
                }
                "escape" if self.chat_thread.is_some() => self.chat_thread = None,
                "escape" => self.menu = Menu::None,
                "enter" if ks.modifiers.shift => self.chat_buf.push(' '),
                "enter" => self.chat_send(),
                "tab" => {
                    if !self.chat_suggestions().is_empty() {
                        let a = Action::ChanMention(0);
                        return self.run(a, window, cx);
                    }
                }
                _ => {
                    if !Self::edit_buf(&mut self.chat_buf, &mut self.edit_fresh, ks, typed, cx) {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.menu == Menu::Plus && self.label_editing {
            match ks.key.as_str() {
                "escape" | "enter" | "tab" => self.label_editing = false,
                _ => {
                    if !Self::edit_buf(&mut self.label, &mut self.edit_fresh, ks, typed, cx) {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            return cx.notify();
        }
        match ks.key.as_str() {
            "escape" if self.menu == Menu::Palette && self.flow.is_some() => self.flow_back(),
            "backspace" if self.menu == Menu::Palette && self.flow.is_some() && self.query.is_empty() => self.flow_back(),
            "escape" => self.menu = Menu::None,
            _ if self.menu != Menu::Palette => return,
            "up" => self.sel = self.sel.saturating_sub(1),
            "down" => self.sel = (self.sel + 1).min(self.palette_items().len().saturating_sub(1)),
            "enter" => {
                if let Some(it) = self.palette_items().get(self.sel) {
                    let a = it.action;
                    self.run(a, window, cx);
                }
            }
            "p" if ks.modifiers.platform => self.menu = Menu::None,
            _ => {
                if !Self::edit_buf(&mut self.query, &mut self.edit_fresh, ks, typed, cx) {
                    return;
                }
                self.sel = 0;
                self.flow_search(cx);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The keys every text field understands, like a real Mac input: ⌘A selects all,
    /// ⌘⌫ clears, ⌥⌫ deletes a word, ⌘C/⌘X/⌘V copy, cut and paste, typing over a
    /// selection replaces it. `all` is the field's "everything is selected" state.
    /// Returns false for keys that aren't about the text (arrows, Enter…).
    /// Keeps the group name/description you were typing (Enter, or leaving the field).
    fn commit_chat_edit(&mut self) {
        let Some(name) = self.chat_edit.take() else { return };
        let text = self.chat_edit_buf.trim().to_string();
        if name {
            if let Ok(n) = crate::team::rename(&self.team, &self.chan, &text) {
                self.chan = n;
            }
        } else {
            crate::team::set_topic(&self.team, &self.chan, &text);
        }
    }

    fn edit_buf(buf: &mut String, all: &mut bool, ks: &gpui::Keystroke, typed: Option<&str>, cx: &mut App) -> bool {
        let cmd = ks.modifiers.platform;
        match ks.key.as_str() {
            "a" if cmd => *all = !buf.is_empty(),
            "c" if cmd => cx.write_to_clipboard(gpui::ClipboardItem::new_string(buf.clone())),
            "x" if cmd => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(buf.clone()));
                buf.clear();
                *all = false;
            }
            "v" if cmd => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    if std::mem::take(all) {
                        buf.clear();
                    }
                    buf.push_str(t.lines().next().unwrap_or(""));
                }
            }
            "backspace" if cmd || *all => {
                buf.clear();
                *all = false;
            }
            "backspace" if ks.modifiers.alt => {
                let t = buf.trim_end().len();
                buf.truncate(t);
                let cut = buf.rfind(|c: char| c.is_whitespace() || "/-_.".contains(c)).map(|i| i + 1).unwrap_or(0);
                buf.truncate(cut);
            }
            "backspace" => {
                buf.pop();
            }
            _ if cmd => return false,
            _ => match typed {
                Some(c) => {
                    if std::mem::take(all) {
                        buf.clear();
                    }
                    buf.push_str(c);
                }
                None => {
                    *all = false;
                    return false;
                }
            },
        }
        true
    }

    /// Runs whatever the pressed keys are bound to. False when they're bound to nothing.
    fn try_bind(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(i) = keys::of(&event.keystroke).and_then(|c| keys::lookup(&c)) else { return false };
        let id = keys::BINDS[i].id;
        if id == "voice" && self.config.mic_hold {
            if !event.is_held {
                self.voice_down(cx);
            }
            return true;
        }
        match action_of(id) {
            Some(a) => {
                self.run(a, window, cx);
                true
            }
            None => false,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if !ks.modifiers.platform {
            return;
        }
        if self.try_bind(event, window, cx) {
            return cx.stop_propagation();
        }
        match ks.key.as_str() {
            // ⌘S also slides the sidebar, unless you gave ⌘S to something else.
            "s" if !ks.modifiers.shift && !ks.modifiers.control && !ks.modifiers.alt => self.toggle_sidebar(cx),
            // ⌘L: type an address into the browser in front (like every browser).
            "l" if !ks.modifiers.shift && !ks.modifiers.control && !ks.modifiers.alt && self.session(self.active).is_some_and(|s| matches!(s.kind, Kind::Web(_))) => {
                let id = self.active;
                self.start_edit(id, EditKind::Url, cx);
            }
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() && k != "0" => {
                if let Some(&id) = self.ordered().get((k.as_bytes()[0] - b'1') as usize) {
                    self.select(id, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn key_up(&mut self, event: &gpui::KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.config.mic_hold && event.keystroke.key == keys::key_of(&keys::combo(keys::index("voice").unwrap_or(0))) && matches!(self.voice.state, voice::State::Recording { .. }) {
            self.voice_up(cx);
            if let Some(v) = self.session(self.active).and_then(|s| s.term()) {
                v.read(cx).focus(window);
            }
            cx.stop_propagation();
        }
    }

    /// Working = printed in the last second. When it goes quiet in the background,
    /// the session asks for attention (dot in the sidebar, badge in the dock).
    fn update_activity(&mut self, focused: bool, cx: &App) -> bool {
        let mut any_working = false;
        let active = self.active;
        let mut ring = false;
        for s in self.sessions.iter_mut() {
            let Kind::Term(v) = &s.kind else { continue };
            let v = v.read(cx);
            let working = v.started.elapsed() > Duration::from_secs(3) && v.last_output.elapsed() < Duration::from_millis(1200);
            if working {
                s.busy_since.get_or_insert_with(Instant::now);
                // Agents show their ring right away; plain shells only after a real job.
                if s.agent.is_some() || s.busy_since.is_some_and(|t| t.elapsed() > Duration::from_secs(4)) {
                    s.was_busy = true;
                }
                any_working = true;
            } else {
                let long = s.busy_since.take().is_some_and(|t| t.elapsed() > Duration::from_secs(5));
                if std::mem::take(&mut s.was_busy) && (s.agent.is_some() || long) && (s.id != active || !focused) {
                    s.attention = true;
                    ring = true;
                }
            }
            if s.id == active && focused {
                s.attention = false;
            }
        }
        if ring {
            alert::ring(&self.config.sound_done, self.config.notify);
        }
        any_working
    }

    fn minimized(&self) -> Vec<u64> {
        self.cur_ws().map(|w| self.workspaces[w].floats.iter().filter(|f| f.minimized).map(|f| f.id).collect()).unwrap_or_default()
    }

    fn menu_bounds(&self, vp: gpui::Size<Pixels>, content_x: f32) -> Option<Bounds<Pixels>> {
        // Never taller than the window: what doesn't fit scrolls inside the menu.
        let right = |w: f32, h: f32| {
            if let Some(at) = self.plus_at.filter(|_| matches!(self.menu, Menu::Plus | Menu::Templates | Menu::Hosts | Menu::Accounts(_))) {
                // Opened from the sidebar's +: its left edge sits under the button.
                let x = (at.x - px(w - 24.)).max(px(10.)).min(vp.width - px(10. + w));
                let y = at.y + px(16.);
                return Some(Bounds::new(point(x, y), gpui::size(px(w), px(h).min(vp.height - y - px(12.)))));
            }
            Some(Bounds::new(point(vp.width - px(10. + w), px(TITLEBAR_H + 2.)), gpui::size(px(w), px(h).min(vp.height - px(TITLEBAR_H + 14.)))))
        };
        match self.menu {
            Menu::None => None,
            Menu::Plus => right(PLUS_W, plus_height()),
            Menu::Groups => {
                let n = self.workspaces.iter().filter(|w| !w.order().is_empty()).count();
                // Workspaces, a line, the icon picker (2 rows of 6), a line, the two actions.
                let h = 6.0 + CHECK_H * n as f32 + 9.0 + 28.0 + 2.0 * 34.0 + 4.0 + 9.0 + 2.0 * CHECK_H + 6.0;
                let y = TITLEBAR_H + 2.0;
                let gx = PILL_X_TOP;
                Some(Bounds::new(point(px(gx.max(content_x)), px(y)), gpui::size(px(236.), px(h).min(vp.height - px(y + 12.)))))
            }
            Menu::Templates => right(PLUS_W, 12.0 + 28.0 + ROW_H * TEMPLATES.len() as f32),
            Menu::Hosts => right(PLUS_W, 12.0 + 28.0 + ROW_H * (self.hosts.len().max(1) + 1) as f32 + 9.0),
            Menu::Accounts(_) => {
                let h = 6.0 + 28.0 + ACCOUNT_H * self.accounts.len() as f32 + 9.0 + ROW_H + 6.0;
                if self.accounts_low {
                    Some(Bounds::new(point(vp.width - px(12. + ACCOUNTS_W), vp.height - px(12. + DOCK_H + 10. + h)), gpui::size(px(ACCOUNTS_W), px(h))))
                } else {
                    right(ACCOUNTS_W, h)
                }
            }
            Menu::Issues => {
                let n = issues::load().iter().filter(|i| !i.done).count().min(6);
                let h = 6.0 + 28.0 + 74.0 + 10.0 + if n > 0 { 28.0 + n as f32 * 44.0 } else { 34.0 } + 8.0;
                let w = 380.0;
                Some(Bounds::new(point(vp.width - px(12. + w), vp.height - px(12. + DOCK_H + 10. + h)), gpui::size(px(w), px(h))))
            }
            Menu::Downloads => {
                let n = web::downloads().len().clamp(1, 8);
                right(DL_W, 6.0 + 28.0 + DL_ROW_H * n as f32 + 9.0 + ROW_H + 6.0)
            }
            Menu::Agents => {
                let h = 6.0 + 28.0 + ROW_H * self.agents.len().max(1) as f32 + 6.0;
                Some(Bounds::new(point(vp.width - px(12. + AGENTS_W), vp.height - px(12. + DOCK_H + 10. + h)), gpui::size(px(AGENTS_W), px(h))))
            }
            Menu::Channel => {
                if let Some(r) = self.chan_rect {
                    let w = r.size.width.min(vp.width - px(20.));
                    let h = r.size.height.min(vp.height - px(TITLEBAR_H + 10.));
                    let x = r.origin.x.min(vp.width - px(80.)).max(px(0.));
                    let y = r.origin.y.min(vp.height - px(60.)).max(px(TITLEBAR_H));
                    return Some(Bounds::new(point(x, y), gpui::size(w, h)));
                }
                let w = CHAN_W.min(f32::from(vp.width) - content_x - 12.0);
                let t = TITLEBAR_H;
                Some(Bounds::new(point(px(content_x), px(t)), gpui::size(px(w), vp.height - px(t + 12.))))
            }
            Menu::Sounds(_) => right(SETTINGS_W, 6.0 + 36.0 + ROW_H * (1 + alert::sounds().len()) as f32 + 6.0),
            Menu::Keys => right(SETTINGS_W, 6.0 + 36.0 + ROW_H * keys::BINDS.len() as f32 + 9.0 + ROW_H + 6.0),
            Menu::Settings => right(SETTINGS_W, settings_height(self.remote.is_some(), if self.tunnel.is_some() { self.tunnel_qr.is_some() } else { self.remote_qr.is_some() }, self.config.backdrop == "photo") + self.wa_height()),
            Menu::Session(_) => {
                let h = session_menu_height(self.menu_target.is_some());
                let x = f32::from(self.menu_anchor.x).min(f32::from(vp.width) - SESSION_W - 10.0).max(10.0);
                let y = f32::from(self.menu_anchor.y).min(f32::from(vp.height) - h - 10.0).max(TITLEBAR_H);
                Some(Bounds::new(point(px(x), px(y)), gpui::size(px(SESSION_W), px(h))))
            }
            Menu::Palette => {
                // Spotlight-style: in the middle of the window, a little above centre.
                let n = self.palette_items().len().clamp(1, PAL_ROWS) as f32;
                let h = 60.0 + 1.0 + 12.0 + PAL_ROW_H * n + 38.0;
                let w = PAL_W.min(f32::from(vp.width) - 40.0);
                let x = (f32::from(vp.width) - w) / 2.0;
                let y = (f32::from(vp.height) * 0.18).max(TITLEBAR_H + 8.0);
                Some(Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h))))
            }
        }
    }
}

const SESSION_W: f32 = 236.0;
const SETTINGS_W: f32 = 344.0;

fn session_menu_height(split: bool) -> f32 {
    6.0 + ROW_H + if split { 9.0 + 28.0 + ROW_H * 4.0 } else { 0.0 } + 9.0 + ROW_H * 2.0 + 6.0
}

fn settings_height(remote_on: bool, qr: bool, photo: bool) -> f32 {
    // pad · tabs, background (picture) · text, copy, mic · 2 sounds, bounce · remote · (QR) · pad
    8.0 + SET_H * 2.0 + if photo { SET_H } else { 0.0 } + 9.0 + SET_H * 3.0 + 9.0 + SET_H * 3.0 + 9.0 + SET_H + SET_H + if remote_on && qr { QR_BOX + 62.0 } else { 0.0 } + 9.0 + SET_H * 2.0 + 9.0 + SET_H * 3.0 + 8.0
}

const QR_BOX: f32 = 156.0;
const CHAN_W: f32 = 460.0;
const EMOJIS: [&str; 16] = ["👍", "❤️", "😂", "🎉", "🙏", "👀", "🔥", "✅", "❌", "🚀", "🤔", "💯", "😅", "👏", "⚠️", "💡"];
const QUICK: [&str; 6] = ["👍", "✅", "👀", "🎉", "❤️", "😂"];

fn plus_height() -> f32 {
    6.0 + ROW_H * 2.0 + 9.0 + 28.0 + 34.0 + 42.0 + ROW_H * AGENTS.len() as f32 + 9.0 + 28.0 + ROW_H * 3.0 + 9.0 + ROW_H + 6.0
}

// ---------- small building blocks ----------

/// One icon scale for the whole app: every control icon is ICON; ICON_SM is only for
/// inline marks inside text rows (chevrons, close badges, checks); ICON_LG for big drop tiles.
const ICON: f32 = 16.0;
const ICON_SM: f32 = 12.0;
const ICON_LG: f32 = 20.0;
const TB_SIZE: f32 = 36.0;

/// What a workspace can show on top (its menu lets you pick; folder until you do).
const WS_ICONS: [&str; 12] = ["folder", "code", "terminal", "globe", "sparkle", "box", "layers", "image", "message", "pencil", "play", "server"];

fn ws_icon(w: &Ws) -> &str {
    w.icon.as_deref().unwrap_or("folder")
}
const TB_ICON: f32 = 20.0;

fn icon(name: &str, size: f32, color: Hsla) -> impl IntoElement {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// Two-tone icon like the Govi sidebar: a soft tinted fill under the outline.
fn duo(name: &str, size: f32, color: Hsla) -> impl IntoElement {
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .child(div().absolute().top_0().left_0().child(icon(&format!("{name}-fill"), size, color.opacity(0.28))))
        .child(div().absolute().top_0().left_0().child(icon(name, size, color)))
}

fn icon_button(id: impl Into<SharedString>, name: &str) -> gpui::Stateful<gpui::Div> {
    icon_button_colored(id, name, theme::icon())
}

fn icon_button_colored(id: impl Into<SharedString>, name: &str, color: Hsla) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover_row()))
        .active(|s| s.bg(theme::press_row()))
        .child(icon(name, ICON, color))
}

/// How a chrome button looks: resting, switched on (its menu/panel is open), or
/// off (nothing it could do right now: faint, no hover, no click).
#[derive(Clone, Copy, PartialEq)]
enum St {
    Idle,
    On,
    Off,
}

const DL_W: f32 = 320.0;
const DL_ROW_H: f32 = 46.0;

/// "3.4 MB", "820 KB".
fn human_size(b: i64) -> String {
    let b = b.max(0) as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{b:.0} B")
    }
}

thread_local! {
    /// The download ring as drawn (it eases toward the real progress), and when the last one finished.
    static DL_SHOWN: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    static DL_DONE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    static DL_RUNNING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Safari's download button: a circled arrow; while something downloads, a ring fills round it
/// (smoothly, spinning when the size is unknown) and flashes full when it's done.
/// Dim (and not clickable) until the browser has saved something.
fn download_button(v: &Velvet, d: &Dispatch) -> gpui::Stateful<gpui::Div> {
    let list = web::downloads();
    let running: Vec<&web::Download> = list.iter().filter(|x| !x.done && !x.failed).collect();
    let open = v.menu == Menu::Downloads;
    let st = if open { St::On } else if list.is_empty() { St::Off } else { St::Idle };
    let was = DL_RUNNING.with(|c| c.replace(!running.is_empty()));
    if was && running.is_empty() {
        DL_DONE.with(|c| c.set(Some(Instant::now())));
    }
    if running.is_empty() {
        DL_SHOWN.with(|c| c.set(0.0));
        let done = DL_DONE.with(|c| c.get()).map(|t| t.elapsed().as_secs_f32()).filter(|e| *e < 0.9);
        let b = tb_big("tb-dl", "download", st, 0);
        // Just finished: the full ring opens out and fades, the way Safari says "done".
        let b = match done {
            Some(_) => b.child(
                canvas(|_, _, _| {}, move |b, _, window, _| {
                    let Some(e) = DL_DONE.with(|c| c.get()).map(|t| t.elapsed().as_secs_f32()) else { return };
                    if e >= 0.9 {
                        return;
                    }
                    window.request_animation_frame();
                    let k = e / 0.9;
                    let ease = 1.0 - (1.0 - k).powi(3);
                    arc(b.center(), 10.5 + 5.0 * ease, 0.0, 360.0, 2.0 * (1.0 - k) + 0.5, theme::accent().opacity(1.0 - k), window);
                })
                .absolute()
                .size_full(),
            ),
            None => b,
        };
        return if list.is_empty() { b } else { b.on_click(act(d, Action::ToggleMenu(Menu::Downloads))) };
    }
    let (got, total) = running.iter().fold((0i64, 0i64), |a, x| (a.0 + x.got, a.1 + x.total.max(0)));
    let frac = if total > 0 { (got as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
    let unknown = total <= 0;
    let ring = canvas(|_, _, _| {}, move |b, _, window, _| {
        // Keeps moving while it downloads: the fill glides to the real number, an unknown size spins.
        window.request_animation_frame();
        let c = b.center();
        let t = crate::workspace::anim_clock();
        arc(c, 10.5, 0.0, 360.0, 1.8, theme::ink().opacity(0.22), window);
        if unknown {
            arc(c, 10.5, t * 320.0, 70.0, 2.2, theme::accent(), window);
        } else {
            let shown = DL_SHOWN.with(|s| {
                let v = s.get() + (frac - s.get()) * 0.12;
                s.set(v);
                v
            });
            if shown > 0.002 {
                arc(c, 10.5, -90.0, 360.0 * shown, 2.2, theme::accent(), window);
            }
        }
    })
    .absolute()
    .size_full();
    // The arrow bobs a little while it comes down.
    let t = anim_clock();
    let bob = (t * 4.0).sin() * 1.2;
    div()
        .id("tb-dl")
        .relative()
        .size(px(TB_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .active(|s| s.opacity(0.7))
        .child(ring)
        .child(div().mt(px(bob)).child(icon("arrow-down@b", TB_ICON - 5.0, theme::ink_on())))
        .on_click(act(d, Action::ToggleMenu(Menu::Downloads)))
}

/// Seconds since Velvet started, for things that move on their own.
pub(crate) fn anim_clock() -> f32 {
    thread_local! { static T0: Instant = Instant::now(); }
    T0.with(|t| t.elapsed().as_secs_f32())
}

/// One file in the downloads menu: name, size or progress; click shows it in the Finder.
fn download_row(i: usize, dl: &web::Download, d: &Dispatch) -> gpui::Stateful<gpui::Div> {
    let sub = if dl.failed {
        "Falhou".to_string()
    } else if dl.done {
        human_size(dl.total.max(dl.got))
    } else if dl.total > 0 {
        format!("{} de {}", human_size(dl.got), human_size(dl.total))
    } else {
        format!("{} baixados…", human_size(dl.got))
    };
    let frac = dl.fraction();
    let running = !dl.done && !dl.failed;
    div()
        .id(("dl", i))
        .mx(px(8.))
        .h(px(DL_ROW_H))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::menu_hover()))
        .on_click(act(d, Action::RevealDownload(i)))
        .child(icon(if dl.failed { "x" } else { "file" }, ICON, if dl.failed { theme::rec() } else { theme::icon() }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(dl.name.clone()))
                .when(running, |s| {
                    s.child(
                        div().h(px(3.)).w_full().rounded_full().bg(theme::wash(0.12))
                            .child(div().h_full().w(gpui::relative(frac.max(0.03))).rounded_full().bg(theme::accent())),
                    )
                })
                .child(div().text_size(px(11.)).text_color(theme::text_faint()).whitespace_nowrap().child(sub)),
        )
        .when(dl.done, |s| s.child(icon("search", ICON_SM, theme::text_faint())))
}

fn tb_button(id: &'static str, name: &str, st: St, badge: usize) -> gpui::Stateful<gpui::Div> {
    tb_button_at(id, name, st, badge, 28.0, ICON)
}

/// The toolbar's buttons: Safari-sized (34 pt, 19 pt icons).
fn tb_big(id: &'static str, name: &str, st: St, badge: usize) -> gpui::Stateful<gpui::Div> {
    tb_button_at(id, &format!("{name}@b"), st, badge, TB_SIZE, TB_ICON)
}

fn tb_button_at(id: &'static str, name: &str, st: St, badge: usize, size: f32, ic: f32) -> gpui::Stateful<gpui::Div> {
    let color = match st {
        St::Idle => theme::ink(),
        St::On => theme::ink_on(),
        St::Off => theme::ink_off(),
    };
    let mut b = div()
        .id(id)
        .relative()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .group(SharedString::from(format!("lit-{id}")))
        .child(lit_icon(id, name, ic, color, st != St::Off));
    // No disc under the mouse: the icon just turns brighter (and dims a touch while pressed).
    // "On" is a bright icon with a small dot under it.
    b = match st {
        St::Off => b.cursor_default(),
        St::On => b
            .cursor_pointer()
            .active(|s| s.opacity(0.7))
            .child(div().absolute().bottom(px(1.)).left(px(size / 2.0 - 1.5)).size(px(3.)).rounded_full().bg(theme::ink_on())),
        St::Idle => b.cursor_pointer().active(|s| s.opacity(0.7)),
    };
    if badge > 0 {
        b = b.child(
            div().absolute().top(px(2.)).right(px(1.)).min_w(px(13.)).h(px(13.)).px(px(3.)).rounded_full().bg(theme::attention())
                .flex().items_center().justify_center().text_size(px(8.5)).font_weight(FontWeight::BOLD).text_color(gpui::black())
                .child(SharedString::from(badge.min(9).to_string())),
        );
    }
    b
}

/// An icon that brightens while the mouse is over its button (group `id`): the bright copy
/// fades in over the normal one.
fn lit_icon(id: &str, name: &str, size: f32, color: Hsla, live: bool) -> gpui::AnyElement {
    if !live {
        return icon(name, size, color).into_any_element();
    }
    let g: SharedString = format!("lit-{id}").into();
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .child(div().absolute().top_0().left_0().child(icon(name, size, color)))
        .child(div().absolute().top_0().left_0().opacity(0.).group_hover(g, |s| s.opacity(1.)).child(icon(name, size, theme::ink_on())))
        .into_any_element()
}

/// The small buttons in a pane's header.
/// A divider's grab strip: the gap plus a few points into each pane, so it's easy to catch.
fn fat_hit(d: &Divider) -> Bounds<Pixels> {
    const PAD: f32 = 13.0;
    let h = d.hit;
    match d.dir {
        Dir::Row => Bounds::new(point(h.origin.x - px(PAD), h.origin.y), gpui::size(h.size.width + px(2. * PAD), h.size.height)),
        Dir::Col => Bounds::new(point(h.origin.x, h.origin.y - px(PAD)), gpui::size(h.size.width, h.size.height + px(2. * PAD))),
    }
}

const RED: u32 = 0xff5f57ff;
const YELLOW: u32 = 0xfebc2eff;
const GREEN: u32 = 0x28c840ff;

/// One of the Mac's window lights: a coloured dot whose glyph shows when the
/// mouse is over the three of them.
fn light(id: (&'static str, usize), name: &str, color: u32, g: &SharedString) -> gpui::Stateful<gpui::Div> {
    let c: Hsla = gpui::rgba(color).into();
    let rim = gpui::hsla(c.h, c.s, (c.l * 0.78).max(0.), 1.);
    div()
        .id(id)
        .size(px(13.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .bg(c)
        .border_1()
        .border_color(rim)
        .active(move |s| s.bg(gpui::hsla(c.h, c.s, c.l * 0.82, 1.)))
        .child(div().opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)).child(icon(&format!("{name}@b"), 8., gpui::hsla(0., 0., 0., 0.6))))
}

fn head_button(id: (&'static str, usize), name: &str, color: Hsla) -> gpui::Stateful<gpui::Div> {
    // The window buttons take the Mac's own traffic-light colours under the mouse
    // (close red, minimize yellow, zoom green), keeping Velvet's icons.
    let mac = match name {
        "x" => Some(gpui::rgba(0xff5f57ff)),
        "minus" => Some(gpui::rgba(0xfebc2eff)),
        "maximize" | "minimize" | "square" => Some(gpui::rgba(0x28c840ff)),
        _ => None,
    };
    let close = mac.is_some();
    let paper = theme::mode() == 2;
    let (hov, prs) = if paper { (gpui::hsla(0., 0., 0., 0.07), gpui::hsla(0., 0., 0., 0.12)) } else { (gpui::hsla(0., 0., 1., 0.10), gpui::hsla(0., 0., 1., 0.16)) };
    let g: SharedString = format!("hb-{}-{}", id.0, id.1).into();
    div()
        .id(id)
        .group(g.clone())
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .when_some(mac, |d, c| d.hover(move |s| s.bg(c)))
        .when(!close, move |d| d.hover(move |s| s.bg(hov)))
        .active(move |s| s.bg(prs))
        // Over the colour the glyph turns dark, like the Mac's.
        .child(
            div()
                .relative()
                .size(px(15.))
                .child(div().absolute().top_0().left_0().when(close, |d| d.group_hover(g.clone(), |s| s.opacity(0.))).child(icon(&format!("{name}@b"), 15., color)))
                .when(close, |d| d.child(div().absolute().top_0().left_0().opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)).child(icon(&format!("{name}@b"), 15., gpui::hsla(0., 0., 0., 0.62))))),
        )
}

fn rounded_rect(b: Bounds<Pixels>, r: f32) -> Vec<gpui::Point<Pixels>> {
    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (x1, y1) = (x0 + f32::from(b.size.width), y0 + f32::from(b.size.height));
    let mut pts = vec![];
    let corners = [(x1 - r, y0 + r, -90.0f32), (x1 - r, y1 - r, 0.0), (x0 + r, y1 - r, 90.0), (x0 + r, y0 + r, 180.0)];
    for (cx, cy, start) in corners {
        for i in 0..=12 {
            let a = (start + 7.5 * i as f32).to_radians();
            pts.push(point(px(cx + r * a.cos()), px(cy + r * a.sin())));
        }
    }
    pts
}

fn arc(center: gpui::Point<Pixels>, r: f32, from: f32, sweep: f32, width: f32, color: Hsla, window: &mut Window) {
    let steps = ((sweep.abs() / 6.0).ceil() as usize).max(2);
    let mut b = PathBuilder::stroke(px(width));
    for i in 0..=steps {
        let a = (from + sweep * i as f32 / steps as f32).to_radians();
        let p = point(center.x + px(r * a.cos()), center.y + px(r * a.sin()));
        if i == 0 { b.move_to(p) } else { b.line_to(p) }
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn section(label: &str) -> gpui::Div {
    div()
        .px(px(14.))
        .pt(px(16.))
        .pb(px(5.))
        .text_size(px(11.4))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_faint())
        .child(SharedString::from(label.to_string()))
}

/// A one-line text field look: the text (or a placeholder) with the yellow caret.
fn rgba_sel() -> Hsla {
    gpui::rgba(0x3a62d8aa).into()
}

fn field_text(text: &str, placeholder: &str, editing: bool, size: f32) -> gpui::Div {
    field_text_sel(text, placeholder, editing, size, false)
}

/// Same, with the text shown selected (blue highlight), as when a rename starts.
fn field_text_sel(text: &str, placeholder: &str, editing: bool, size: f32, selected: bool) -> gpui::Div {
    let empty = text.is_empty();
    let shown: SharedString = if empty { placeholder.to_string().into() } else { text.to_string().into() };
    let mut d = div().flex().items_center().min_w_0().overflow_hidden();
    if editing && empty {
        d = d.child(div().w(px(1.5)).h(px(size + 2.)).bg(theme::caret()));
    }
    d = d.child(
        div()
            .text_size(px(size))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .text_color(if empty { theme::text_faint() } else { theme::text() })
            .when(selected && !empty, |d| d.bg(rgba_sel()).rounded(px(3.)))
            .child(shown),
    );
    if editing && !empty {
        d = d.child(div().ml(px(1.)).w(px(1.5)).h(px(size + 2.)).flex_none().bg(theme::caret()));
    }
    d
}

impl Render for Velvet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fullscreen = window.is_fullscreen();
        let vp = window.viewport_size();
        // The sidebar button hides whichever tabs are showing: the sidebar, or the strip on top.
        let tabs_top = self.config.tabs_top;
        // Browser mode: just the page, its tabs on top and the terminal floating.
        let bm = self.cur_ws().is_some_and(|w| self.workspaces[w].browse.is_some());
        let e = if tabs_top || bm { 0.0 } else { self.sidebar_t() };
        // Tabs on top: the sidebar button hides the whole toolbar; the top edge brings it back.
        let hide_top = tabs_top && !self.sidebar_open && !bm;
        if !hide_top {
            self.top_peek = false;
        }
        let peek = hide_top && self.top_peek;
        self.top_solid = peek;
        let strip = tabs_top && !bm && (self.sidebar_open || peek);
        let row = strip && self.tab_row();
        let lights_off = hide_top && !peek;
        if lights_off != self.lights_hidden && glass::traffic_lights(!lights_off) {
            self.lights_hidden = lights_off;
        }
        // The traffic lights sit in the middle of the toolbar's row, like Safari's.
        if !self.fullscreen {
            glass::center_traffic_lights((7.0 + PILL_H / 2.0) as f64 * 2.0, 18.0);
        }
        if row {
            self.step_tabs(window);
        } else {
            self.tab_area.set(Bounds::default());
        }
        // Safari: the toolbar, and under it the tabs once there are two or more.
        // The tabs live inside the address field (Safari's compact layout): no second row.
        let top = if hide_top { 12.0 } else { TITLEBAR_H };
        let pill_x = if tabs_top { PILL_X_TOP } else { PILL_X };
        let mode = theme::mode();
        let any_working = self.update_activity(window.is_window_active(), cx);
        let menu_p = (self.menu_at.elapsed().as_secs_f32() * 1000.0 / MENU_MS).min(1.0);
        let since = self.started.elapsed().as_secs_f32();
        let splashing = since < SPLASH_END;
        let copied = self.copied_at.map(|t| t.elapsed() < Duration::from_millis(1200)).unwrap_or(false);
        let voice_busy = !matches!(self.voice.state, voice::State::Idle) || self.voice.busy > 0;
        if self.voice.error.as_ref().is_some_and(|e| e.1.elapsed() > Duration::from_secs(5)) {
            self.voice.error = None;
        }
        let files_over = cx.has_active_drag() && self.drag.is_none();
        if files_over {
            self.throw_at.get_or_insert_with(Instant::now);
        } else {
            self.throw_at = None;
            self.throw_hover = None;
        }
        let throwing = files_over || self.throw_sent.as_ref().is_some_and(|s| s.2.is_none() || s.1.elapsed() < Duration::from_millis(3400));
        if throwing {
            window.request_animation_frame();
        }
        if self.sidebar_at.elapsed().as_secs_f32() * 1000.0 < SIDEBAR_MS || splashing || voice_busy || (self.menu != Menu::None && menu_p < 1.0) || copied {
            window.request_animation_frame();
        } else if any_working && !self.slow_tick {
            // Agents working only pulse a 7 pt dot here: ~12 repaints a second, not 120.
            self.slow_tick = true;
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(80)).await;
                // Not window.refresh() (repaints every terminal) nor cx.notify() (wakes every overlay).
                let _ = this.update(cx, |v, cx| {
                    v.slow_tick = false;
                    v.pulse.update(cx, |_, cx| cx.notify());
                });
            })
            .detach();
        }

        let sidebar_x = SIDEBAR_X - (SIDEBAR_W + SIDEBAR_X + 4.0) * (1.0 - e);
        let sidebar_h = f32::from(vp.height) - TITLEBAR_H - SIDEBAR_X;
        let content_x = 16.0 + (SIDEBAR_X + SIDEBAR_W + GAP - 16.0) * e;
        let sidebar_bounds = Bounds::new(point(px(sidebar_x), px(TITLEBAR_H)), gpui::size(px(SIDEBAR_W), px(sidebar_h)));
        let sidebar_visible = sidebar_x + SIDEBAR_W > 0.5;
        glass::place(window, 0, sidebar_bounds, SIDEBAR_R, if sidebar_visible && mode != 3 { 1.0 } else { 0.0 });
        // Glass background: one more pane of glass under the whole window.
        let wsz = window.bounds().size;
        glass::place(window, 7, Bounds::new(point(px(0.), px(0.)), wsz), 16.0, if mode == 1 { 1.0 } else { 0.0 });
        // Tabs on top: the first pill is [▣ workspace ▾], as wide as the name needs.
        let p0 = if tabs_top && !bm {
            let n = self.cur_ws().map(|i| self.workspaces[i].label.clone().map(|l| l.to_string()).unwrap_or_else(|| short(&self.workspaces[i].path).to_string())).unwrap_or_default();
            let editing = self.editing.as_ref().is_some_and(|e| e.2 == EditKind::Ws);
            // Just the two icons (the name lives in its menu); renaming opens a field there.
            let _ = n;
            if editing { 3.0 + TB_SIZE + 130.0 + 24.0 } else { 3.0 + TB_SIZE + TB_SIZE + 3.0 }
        } else {
            PILL_A_W
        };
        PILL0_W.with(|c| c.set(p0));
        // The tab strip on top is a capsule of real Liquid Glass too, Safari 26 style.
        // With several tabs the field stretches between the pills to fit them (Safari compact).
        let tab_glass = if row {
            let (left, right) = addr_span(vp);
            Bounds::new(point(px(left), px(7.)), gpui::size(px((right - left).max(160.0)), px(PILL_H)))
        } else {
            addr_bounds(vp)
        };
        let tab_glass_on = strip && !peek && mode != 3;
        glass::place(window, 1, tab_glass, TAB_R, if tab_glass_on { 1.0 } else { 0.0 });
        let pills = top_pills(vp, pill_x);
        let pills_on = !bm && !splashing && !hide_top;
        for (i, (pb, _)) in pills.iter().enumerate() {
            glass::place(window, 2 + i, *pb, PILL_H / 2.0, if pills_on && mode != 3 { 1.0 } else { 0.0 });
        }

        // Where panes go: the tree of the current workspace, laid out in the content area.
        let bottom = if bm && self.minimized().is_empty() { 12.0 } else { BOTTOM };
        self.content = Bounds::new(point(px(content_x), px(top)), gpui::size(vp.width - px(content_x + 12.), vp.height - px(top + bottom)));
        let mut panes = vec![];
        let mut dividers: Vec<Divider> = vec![];
        let wi = self.cur_ws();
        if let Some(w) = wi.map(|i| &self.workspaces[i]) {
            match (w.zoom, &w.layout) {
                (Some(z), Some(l)) if l.contains(z) => panes.push((z, self.content)),
                (_, Some(l)) => l.layout(self.content, &mut panes, &mut dividers, &mut vec![]),
                _ => {}
            }
        }
        // Browser mode: the page sits at ~90% of the window, centered, like a sheet.
        if let Some(web) = wi.and_then(|i| self.workspaces[i].browse.as_ref().map(|b| b.0)) {
            let big = self.web_big();
            for p in panes.iter_mut().filter(|p| p.0 == web) {
                p.1 = big;
            }
        }
        // A page reaches the window's bottom edge: the dock and the minimized strip are their
        // own windows, so they float over it instead of eating a row of the page.
        if !bm {
            let floor = self.content.origin.y + self.content.size.height;
            for p in panes.iter_mut() {
                let page = self.session(p.0).is_some_and(|s| matches!(s.kind, Kind::Web(_)));
                if page && (p.1.origin.y + p.1.size.height - floor).abs() < px(2.) {
                    p.1.size.height += px(BOTTOM - 12.);
                }
            }
        }
        self.pane_rects = panes.clone();
        let pane_alpha = self.step_panes(&mut panes, window);
        let mut floats: Vec<(u64, Bounds<Pixels>)> = wi.map(|i| self.workspaces[i].floats.iter().filter(|f| !f.minimized).map(|f| (f.id, f.b)).collect()).unwrap_or_default();
        const GLIDE_MS: f32 = 280.0;
        let gliding = match self.float_glide {
            Some((gid, from, at)) if self.drag.is_none() => {
                let k = (at.elapsed().as_secs_f32() * 1000.0 / GLIDE_MS).min(1.0);
                if k >= 1.0 {
                    self.float_glide = None;
                    false
                } else {
                    let e = 1.0 - (1.0 - k).powi(3);
                    if let Some(fb) = floats.iter_mut().find(|f| f.0 == gid) {
                        let to = fb.1.origin;
                        fb.1.origin = point(from.x + (to.x - from.x) * e, from.y + (to.y - from.y) * e);
                    }
                    window.request_animation_frame();
                    true
                }
            }
            _ => false,
        };

        // The divider's grip reaches Velvet through a page sitting on it (the gap alone is thin,
        // and a page with its bar hidden starts right at the grip). Only around the pill: a
        // full-length strip would leave a dead line down the page's edge.
        let grabs: Vec<Bounds<Pixels>> = if self.board_on() { vec![] } else {
            dividers.iter().map(|d| {
                let c = d.hit.center();
                let (w, h) = match d.dir { Dir::Row => (px(26.), px(72.)), Dir::Col => (px(72.), px(26.)) };
                Bounds::new(point(c.x - w / 2.0, c.y - h / 2.0), gpui::size(w, h))
            }).collect()
        };
        crate::web::WebView::set_grabs(window, &grabs);

        // Browser panes are native views: move them over their pane's body (or hide them).
        let menu_open = self.menu != Menu::None;
        // A big image open sits over everything Velvet paints: pages hide while it's up.
        let previewing = self.preview.is_some();
        for s in &self.sessions {
            if let Kind::Web(w) = &s.kind {
                // Only what's stacked ABOVE this page gets cut out of it: later floats sit over
                // earlier ones, every float over the tiled panes.
                let above: &[(u64, Bounds<Pixels>)] = match floats.iter().position(|f| f.0 == s.id) {
                    Some(i) => &floats[i + 1..],
                    None => &floats[..],
                };
                let on_board = self.cur_ws().is_some_and(|w| self.workspaces[w].board.on);
                let content = self.content;
                let head = if self.web_bare(s.id) || self.web_pill(s.id) { 0.0 } else { HEAD_H + 4.0 };
                let b = panes.iter().chain(floats.iter()).find(|p| p.0 == s.id).and_then(|p| {
                    let b = p.1;
                    let b = Bounds::new(point(b.origin.x + px(1.), b.origin.y + px(head)), gpui::size(b.size.width - px(2.), b.size.height - px(head + 1.)));
                    // A page is a native view (nothing clips it): on the canvas it's cut to the board.
                    if on_board {
                        let i = b.intersect(&content);
                        (f32::from(i.size.width) > 40.0 && f32::from(i.size.height) > 30.0).then_some(i)
                    } else {
                        Some(b)
                    }
                });
                w.place(window, if previewing || splashing || self.drag.is_some() && matches!(self.drag, Some(Drag::Pane { id, .. }) if id == s.id) { None } else { b });
                // Cards floating over this page (browser mode's terminal) are cut out of it.
                let holes: Vec<(Bounds<Pixels>, f32)> = match b {
                    // Even-odd cutting: a hole inside another would fill back in, so those are skipped.
                    Some(pb) => {
                        let within = |a: &Bounds<Pixels>, b: &Bounds<Pixels>| a.origin.x >= b.origin.x && a.origin.y >= b.origin.y && a.origin.x + a.size.width <= b.origin.x + b.size.width && a.origin.y + a.size.height <= b.origin.y + b.size.height;
                        let mut hs: Vec<(Bounds<Pixels>, f32)> = vec![];
                        for f in above.iter().filter(|f| f.0 != s.id && f.1.intersects(&pb)) {
                            if !hs.iter().any(|h| within(&f.1, &h.0)) {
                                hs.retain(|h| !within(&h.0, &f.1));
                                hs.push((f.1, 12.0));
                            }
                        }
                        // No notch cut for dividers: it left a dead strip down the page's edge.
                        // The gap between panes already grabs the divider.
                        // The hidden toolbar coming down: the page (a native view, over everything
                        // Velvet paints) opens a hole for it, or it would cover the bar.
                        if peek {
                            let bar = Bounds::new(point(px(0.), px(0.)), gpui::size(vp.width, px(TITLEBAR_H)));
                            if bar.intersects(&pb) {
                                hs.push((bar.intersect(&pb), 0.0));
                            }
                        }
                        hs
                    }
                    None => vec![],
                };
                w.set_holes(window, &holes);
            }
        }
        self.sync_web_focus();

        // Menu pops: slides down a few points and fades in, glass and all.
        let pop = ease_back(menu_p);
        let menu_alpha = ease_out(menu_p);
        self.viewport = vp;
        if self.menu == Menu::Channel {
            self.last_chan_bounds = self.menu_bounds(vp, content_x);
        }
        let menu_bounds = self.menu_bounds(vp, content_x).map(|b| {
            let shrink = 1.0 - (0.96 + 0.04 * pop);
            let dw = b.size.width * shrink;
            Bounds::new(point(b.origin.x + dw / 2.0, b.origin.y - px(8.0 * (1.0 - pop))), gpui::size(b.size.width - dw, b.size.height))
        });
        // A menu closing fades out and lifts a little (140 ms) instead of vanishing.
        let mut menu_frame = menu_bounds.map(|b| (b, menu_alpha));
        let mut menu_fading = false;
        if self.menu != Menu::None {
            self.menu_view = self.menu;
            self.menu_gone = None;
            self.menu_last_b = menu_bounds;
        } else if self.menu_view != Menu::None {
            let (at, b) = *self.menu_gone.get_or_insert_with(|| (Instant::now(), self.menu_last_b.unwrap_or_default()));
            let k = at.elapsed().as_secs_f32() / 0.14;
            if k >= 1.0 || b.size.width <= px(1.) {
                self.menu_view = Menu::None;
                self.menu_gone = None;
            } else {
                let e = k * k;
                let dw = b.size.width * 0.03 * e;
                menu_frame = Some((Bounds::new(point(b.origin.x + dw / 2.0, b.origin.y - px(6.0 * e)), gpui::size(b.size.width - dw, b.size.height)), 1.0 - e));
                menu_fading = true;
                window.request_animation_frame();
            }
        }
        OCCLUDE.with(|o| o.borrow_mut().clear());
        self.anim = splashing || voice_busy || (menu_open && menu_p < 1.0) || menu_fading || gliding;
        self.anim_slow = any_working && !self.anim;

        // Where each glass child window sits (window coords) and how visible it is.
        let ui = ((since - SPLASH_HOLD) / (SPLASH_END - SPLASH_HOLD)).clamp(0.0, 1.0);
        let dw = dock_w(self.chips.len(), &self.config);
        let mini = self.minimized();
        let mini_w = 8.0 + MINI_W * mini.len() as f32 + 4.0 * mini.len().saturating_sub(1) as f32;
        let dock_x = vp.width - px(12. + dw);
        let frames = [
            // The toolbar's pills are glass in the main window now (same material as the address field).
            None,
            None,
            None,
            (!bm && dw > 0.0).then(|| (Bounds::new(point(dock_x, vp.height - px(12. + DOCK_H)), gpui::size(px(dw), px(DOCK_H))), ui)),
            menu_frame,
            // With the tabs on top the minimized panes live there (dimmed): no second row of pills.
            (!mini.is_empty() && !strip).then(|| (Bounds::new(point(dock_x - px(10. + mini_w), vp.height - px(12. + DOCK_H)), gpui::size(px(mini_w), px(DOCK_H))), ui)),
            self.usage_chip.filter(|_| !bm).and_then(|i| self.chips.get(i).map(|c| (i, c))).map(|(i, c)| {
                let h = usage_height(self.card_for(&c.src)).min(f32::from(vp.height) - TITLEBAR_H - DOCK_H - 30.0);
                // Sits right above its chip, kept inside the window.
                let x = (f32::from(dock_x) + chip_x(i, &self.config) - USAGE_W / 2.0).min(f32::from(vp.width) - 12.0 - USAGE_W).max(12.0);
                (Bounds::new(point(px(x), vp.height - px(12. + DOCK_H + 10. + h)), gpui::size(px(USAGE_W), px(h))), ui)
            }),
        ];
        let (pill, pill_fading) = self.pill_frame();
        if pill_fading {
            window.request_animation_frame();
        }
        let frames = {
            let [a, b, c, d, e, f, g] = frames;
            [a, b, c, d, e, f, g, pill.filter(|_| !bm)]
        };
        let prev_frames = crate::overlay::FRAMES.with(|f| std::mem::replace(&mut *f.borrow_mut(), frames));
        crate::overlay::wake_new(&prev_frames, cx);
        crate::glass::sync_children(window);

        // Black everywhere except the glass holes: the sidebar, and under the title pills,
        // the dock and the minimized strip, so their native glass bends the real wallpaper.
        let holes: Vec<(Bounds<Pixels>, f32)> = crate::overlay::FRAMES.with(|f| {
            let f = f.borrow();
            [0usize, 1, 2, 3, 5]
                .iter()
                .filter_map(|&i| f[i].filter(|(_, a)| *a > 0.5).map(|(b, _)| (b, crate::overlay::RADII[i])))
                .chain(tab_glass_on.then_some((tab_glass, TAB_R)))
                .chain(pills.iter().filter(|_| pills_on).map(|(pb, _)| (*pb, PILL_H / 2.0)))
                .collect()
        });
        let mask = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let mut b = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions::default().with_fill_rule(FillRule::EvenOdd)));
                let o = bounds.origin;
                let s = bounds.size;
                b.add_polygon(&[o, point(o.x + s.width, o.y), point(o.x + s.width, o.y + s.height), point(o.x, o.y + s.height)], true);
                if sidebar_visible {
                    b.add_polygon(&rounded_rect(sidebar_bounds, SIDEBAR_R), true);
                }
                for (hb, r) in &holes {
                    b.add_polygon(&rounded_rect(*hb, *r), true);
                }
                if let Ok(path) = b.build() {
                    let c = match mode {
                        1 => gpui::hsla(0., 0., 0., 0.28),
                        2 => gpui::hsla(0., 0., 1., 1.),
                        _ => gpui::black(),
                    };
                    window.paint_path(path, c);
                }
            },
        )
        .absolute()
        .size_full();

        let titlebar = self.render_titlebar(cx);
        let sidebar = self.render_sidebar(sidebar_bounds, cx);

        let mut root = div()
            .id("velvet")
            .size_full()
            .relative()
            .font_family(UI_FONT)
            .text_color(theme::text())
            .capture_key_down(cx.listener(Self::capture_key))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.chat_focus = false))
            .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.chat_edit.is_some() {
                    this.commit_chat_edit();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .when(mode != 3, |d| d.child(mask))
            .when(mode == 3, |d| d.children(self.render_photo(sidebar_visible.then_some(sidebar_bounds))))
            .child(sidebar)
            .when(strip && !peek, |d| d.child(self.render_address(tab_glass, cx)))
            .when(pills_on, |d| d.children(self.render_pills(&pills, window, cx)))
            ;

        let board_wi = wi.filter(|&i| self.workspaces[i].board.on);
        if let Some(bi) = board_wi {
            root = root.child(self.render_board(bi, &floats, cx));
        }
        let multi = panes.len() > 1;
        // A closed pane fades and settles back where it was (its neighbours slide into the room).
        let now = Instant::now();
        self.pane_ghosts.retain(|g| now.duration_since(g.1).as_secs_f32() < 0.2);
        for &(gb, at) in &self.pane_ghosts {
            let k = now.duration_since(at).as_secs_f32() / 0.2;
            let e = 1.0 - (1.0 - k).powi(3);
            let inset = px(10.0 * e);
            let r = Bounds::new(point(gb.origin.x + inset, gb.origin.y + inset), gpui::size((gb.size.width - inset * 2.0).max(px(0.)), (gb.size.height - inset * 2.0).max(px(0.))));
            root = root.child(div().absolute().left(r.origin.x).top(r.origin.y).w(r.size.width).h(r.size.height).rounded(px(12.)).bg(theme::wash(0.06 * (1.0 - e))).border_1().border_color(theme::wash(0.10 * (1.0 - e))));
        }
        if !self.pane_ghosts.is_empty() {
            window.request_animation_frame();
        }
        for &(id, b) in &panes {
            let a = pane_alpha.get(&id).copied().unwrap_or(1.0);
            let el = theme::on_canvas(|| self.render_pane(id, b, false, multi, copied, cx));
            root = root.child(if a < 0.995 { div().absolute().top_0().left_0().size_full().opacity(a).child(el).into_any_element() } else { el });
        }
        if self.cur_ws().is_some_and(|w| self.workspaces[w].zoom.is_none()) {
            for (i, d) in dividers.iter().enumerate() {
                root = root.child(theme::on_canvas(|| self.render_divider(i, d, cx)));
            }
        }
        let dragging_id = match self.drag {
            Some(Drag::Pane { id, moved: true, .. }) | Some(Drag::Row { id, moved: true, .. }) => Some(id),
            _ => None,
        };
        if let Some(bi) = board_wi {
            // On the canvas the cards live INSIDE the board: clipped to it, under the title bar,
            // the tabs and the sidebar (never painted over them), however far they're dragged.
            let c = self.content;
            let mut inner = div().absolute().left(-c.origin.x).top(-c.origin.y).w(c.origin.x + c.size.width).h(c.origin.y + c.size.height);
            for &(id, b) in &floats {
                inner = inner.child(div().absolute().size_full().child(theme::on_canvas(|| self.render_pane(id, b, true, true, copied, cx))));
            }
            if let Some(src) = self.workspaces[bi].board.linking {
                inner = inner.children(self.render_link_targets(bi, src, cx));
            }
            inner = inner.children(self.render_board_ui(bi, cx));
            root = root.child(div().id("board-cards").absolute().left(c.origin.x).top(c.origin.y).w(c.size.width).h(c.size.height).overflow_hidden().rounded(px(12.)).child(inner));
        } else {
            for &(id, b) in &floats {
                let ghost = dragging_id == Some(id) && self.drop.is_some();
                root = root.child(div().absolute().size_full().when(ghost, |d| d.opacity(0.28)).child(theme::on_canvas(|| self.render_pane(id, b, true, true, copied, cx))));
            }
        }
        // The drop preview glides from spot to spot and fades in and out (no jumps), in a
        // blue strong enough to read over any terminal.
        let target = self.drop.as_ref().filter(|_| dragging_id.is_some()).map(|d| d.rect);
        let now = Instant::now();
        let shown = match (self.drop_anim.get(), target) {
            (None, None) => None,
            (None, Some(t)) => {
                let (dw, dh) = (t.size.width * 0.04, t.size.height * 0.04);
                Some((Bounds::new(point(t.origin.x + dw, t.origin.y + dh), gpui::size(t.size.width - dw * 2.0, t.size.height - dh * 2.0)), 0.0, now))
            }
            (Some((b, a, last)), t) => {
                let dt = now.duration_since(last).as_secs_f32().clamp(0.0, 0.05);
                let k = 1.0 - (-dt * 20.0).exp();
                let to = t.unwrap_or(b);
                let l = |x: Pixels, y: Pixels| x + (y - x) * k;
                let nb = Bounds::new(point(l(b.origin.x, to.origin.x), l(b.origin.y, to.origin.y)), gpui::size(l(b.size.width, to.size.width), l(b.size.height, to.size.height)));
                let goal = if t.is_some() { 1.0 } else { 0.0 };
                Some((nb, a + (goal - a) * (1.0 - (-dt * 18.0).exp()), now))
            }
        };
        let shown = shown.filter(|s| target.is_some() || s.1 > 0.02);
        self.drop_anim.set(shown);
        if let Some((sb, sa, _)) = shown {
            let settled = target.is_some_and(|t| [sb.origin.x - t.origin.x, sb.origin.y - t.origin.y, sb.size.width - t.size.width, sb.size.height - t.size.height].iter().all(|d| f32::from(*d).abs() < 0.5)) && sa > 0.99;
            if !settled {
                window.request_animation_frame();
            }
        }
        if let Some((r, alpha, _)) = shown {
            let title = dragging_id.and_then(|id| self.session(id)).map(|s| s.title(cx)).unwrap_or_default();
            let blue: Hsla = gpui::rgba(0x4f8dffff).into();
            root = root.child(
                div()
                    .absolute()
                    .left(r.origin.x + px(4.))
                    .top(r.origin.y + px(4.))
                    .w(r.size.width - px(8.))
                    .h(r.size.height - px(8.))
                    .opacity(alpha)
                    .rounded(px(14.))
                    .bg(blue.opacity(0.24))
                    .border_2()
                    .border_color(blue)
                    .shadow(vec![gpui::BoxShadow { color: blue.opacity(0.45), offset: point(px(0.), px(0.)), blur_radius: px(18.), spread_radius: px(0.) }])
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!title.is_empty(), |d| d.child(
                        div()
                            .px(px(14.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(blue)
                            .text_color(gpui::white())
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title)),
                    ),
            );
        }

        if let Some(p) = self.preview.clone() {
            root = root.child(self.render_preview(p, cx));
        }
        if let Some(shelf) = self.render_throw(self.content, cx) {
            root = root.child(shelf);
        }
        if let Some(pill) = self.render_voice_status(px(content_x), vp) {
            root = root.child(pill);
        }
        root = root.child(titlebar);

        // The hidden toolbar: the mouse at the top edge brings it down over the panes, and
        // it goes back up once the mouse leaves it.
        if hide_top {
            let bar_h = TITLEBAR_H;
            let me = cx.entity();
            root = root.child(
                canvas(|_, _, _| {}, move |_, _, window, _| {
                    let m = me.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let y = f32::from(ev.position.y);
                        m.update(cx, |this, cx| {
                            let want = if this.top_peek { y < bar_h + 14.0 || this.menu != Menu::None } else { y < 6.0 };
                            if want != this.top_peek {
                                this.top_peek = want;
                                this.peek_at = Instant::now();
                                cx.notify();
                            }
                        });
                    });
                })
                .absolute()
                .size_full(),
            );
            if peek {
                // Slides down from above the window (fast, eased out).
                let k = (self.peek_at.elapsed().as_secs_f32() / 0.18).min(1.0);
                if k < 1.0 {
                    window.request_animation_frame();
                }
                let ease = 1.0 - (1.0 - k).powi(3);
                let floor = if theme::paper() { gpui::hsla(0., 0., 0.97, 0.98) } else { gpui::hsla(0., 0., 0.05, 0.97) };
                root = root.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(-(bar_h + 6.) * (1.0 - ease)))
                        .w_full()
                        .h(px(bar_h + 4.))
                        .opacity(0.4 + 0.6 * ease)
                        .child(div().occlude().absolute().top_0().left_0().size_full().bg(floor).border_b_1().border_color(theme::hairline()).shadow(lift()))
                        .child(self.render_address(tab_glass, cx))
                        .children(self.render_pills(&pills, window, cx)),
                );
            }
        }

        // While something is being dragged, follow the mouse anywhere in the window.
        if self.drag.is_some() {
            let me = cx.entity();
            root = root.child(
                canvas(|_, _, _| {}, move |_, _, window, _| {
                    let m = me.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            m.update(cx, |this, cx| this.drag_move(ev.position, cx));
                        }
                    });
                    let m = me.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            m.update(cx, |this, cx| this.drag_end(window, cx));
                        }
                    });
                })
                .absolute()
                .size_full(),
            );
        }

        // Loose, the channel is a window of its own: clicks around it go to the terminals.
        let loose = self.menu == Menu::Channel && self.chan_rect.is_some();
        if menu_bounds.is_some() && !loose {
            // A channel stays open while you use the sidebar (switch channels, jump to a pane);
            // a click anywhere else closes it.
            let chan = self.menu == Menu::Channel;
            root = root.child(
                div().id("backdrop").absolute().top_0().bottom_0().right_0().left(px(if chan { content_x } else { 0. })).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.menu_shut = Some((this.menu, Instant::now()));
                    this.menu = Menu::None;
                    this.label_editing = false;
                    cx.notify();
                })),
            );
        }
        if splashing {
            root = root.child(self.render_splash(since));
        }
        root.child(div().absolute().size_0().child(self.pulse.clone()))
    }
}

impl Velvet {
    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.cur_ws().and_then(|wi| self.workspaces[wi].browse.as_ref().map(|b| (wi, b.0))).map(|(wi, cur)| self.render_browse_bar(wi, cur, cx));
        let strip = self.config.tabs_top && self.sidebar_open;
        let logo_sig = self.signature.clone();
        let logo_ink = if theme::mode() == 2 { gpui::hsla(0., 0., 0.1, 1.) } else { theme::text() };
        let logo = canvas(|_, _, _| {}, move |b, _, window, _| logo_sig.paint(b, 1.0, px(1.7), logo_ink, window))
            .absolute()
            .left(px(86.))
            .top(px(13.))
            .w(px(54.))
            .h(px(22.));
        div()
            .id("titlebar")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(TITLEBAR_H))
            .on_click({
                let plain = bar.is_none();
                move |ev: &ClickEvent, window, _| {
                    if ev.click_count() == 2 {
                        // The titlebar is painted over the address field and the pills: a double
                        // click there (rename the workspace, select text) must not zoom the window.
                        let vp = window.viewport_size();
                        let p = ev.position();
                        let over = plain
                            && ((strip && addr_bounds(vp).contains(&p))
                                || top_pills(vp, if strip { PILL_X_TOP } else { PILL_X }).iter().any(|(b, _)| b.contains(&p)));
                        if !over {
                            window.titlebar_double_click();
                        }
                    }
                }
            })
            .when(bar.is_none() && !self.config.tabs_top, |d| d.child(logo))
            .children(bar)
    }

    /// The line between two cards: from an edge of `a` to the facing edge of `b` (and whether it runs up/down).
    fn board_seg(&self, wi: usize, a: u64, b: u64) -> Option<(Point<Pixels>, Point<Pixels>, bool)> {
        let (ra, rb) = (self.board_rect(wi, a)?, self.board_rect(wi, b)?);
                let (at, ab, bt, bb) = (ra.origin.y, ra.origin.y + ra.size.height, rb.origin.y, rb.origin.y + rb.size.height);
                let (al, ar, bl, br) = (ra.origin.x, ra.origin.x + ra.size.width, rb.origin.x, rb.origin.x + rb.size.width);
                let (acx, acy, bcx, bcy) = (ra.center().x, ra.center().y, rb.center().x, rb.center().y);
                Some(if ab <= bt {
                    (point(acx, ab), point(bcx, bt), true)
                } else if bb <= at {
                    (point(acx, at), point(bcx, bb), true)
                } else if ar <= bl {
                    (point(ar, acy), point(bl, bcy), false)
                } else {
                    (point(al, acy), point(br, bcy), false)
                })
    }

    /// The board under the cards: dots that move with it, the parts of the pipeline, the
    /// cables between cards (and to each channel), what was drawn, the notes, pictures and
    /// videos. Drag it or scroll it to move around, ⌘-scroll to zoom; drop files on it;
    /// right-click it for what to add.
    fn render_board(&self, wi: usize, floats: &[(u64, Bounds<Pixels>)], cx: &mut Context<Self>) -> gpui::AnyElement {
        let c = self.content;
        let bd = &self.workspaces[wi].board;
        let pan = bd.pan;
        let k = bd.k();
        let dot = if theme::paper() { gpui::hsla(0., 0., 0., 0.22) } else { gpui::hsla(0., 0., 1., 0.17) };
        let grid = canvas(|_, _, _| {}, move |b, _, window, _| {
            // The dots spread and shrink with the zoom (never thinner than a dust).
            let mut step = 26.0 * k;
            while step < 13.0 {
                step *= 2.0;
            }
            let r = (1.9 * k.sqrt()).clamp(1.1, 2.4);
            let (ox, oy) = (f32::from(pan.x - b.origin.x).rem_euclid(step), f32::from(pan.y - b.origin.y).rem_euclid(step));
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let mut y = oy;
            while y < h {
                let mut x = ox;
                while x < w {
                    window.paint_quad(gpui::fill(Bounds::new(point(b.origin.x + px(x - r / 2.), b.origin.y + px(y - r / 2.)), gpui::size(px(r), px(r))), dot).corner_radii(px(r / 2.)));
                    x += step;
                }
                y += step;
            }
        })
        .absolute()
        .size_full();

        // Cables: between cards (who leads whom, who talks to whom) and from each channel's
        // members to its node. Top/bottom when one is above the other, else side to side.
        let groups: Vec<(String, Vec<u64>, String, Option<(String, String)>)> = self
            .team
            .lock()
            .map(|r| r.groups.iter().map(|g| (g.name.clone(), g.members.clone(), g.topic.clone(), g.log.last().map(|m| (m.from.clone(), m.text.clone())))).collect())
            .unwrap_or_default();
        let mut segs: Vec<(Point<Pixels>, Point<Pixels>, bool, u8)> = bd
            .links
            .iter()
            .filter_map(|&(a, b)| {
                let kind = if a >= ITEM_BASE || b >= ITEM_BASE { 2 } else { 0 };
                self.board_seg(wi, a, b).map(|(p, q, v)| (p, q, v, kind))
            })
            .collect();
        for (name, members, _, _) in &groups {
            if let Some(ch) = self.board_chan_id(wi, name) {
                for &m in members {
                    if let Some((p, q, v)) = self.board_seg(wi, m, ch) {
                        segs.push((p, q, v, 1));
                    }
                }
            }
        }
        // Who's talking: a dot flies along the cable from the one who spoke to the one who heard
        // (a post goes to the channel first, then from it to everyone).
        let now = Instant::now();
        let mut waiting = false;
        let flying: Vec<(Point<Pixels>, Point<Pixels>, bool, f32, u8)> = self
            .talks
            .iter()
            .filter_map(|&(a, b, kind, at)| {
                if at > now {
                    waiting = true;
                    return None;
                }
                let t = now.duration_since(at).as_secs_f32() / 1.6;
                if t >= 1.0 {
                    return None;
                }
                let (p0, p3, v) = self.board_seg(wi, a, b)?;
                Some((p0, p3, v, t, kind))
            })
            .collect();
        let talk_send = theme::accent();
        let talk_post = gpui::hsla(200. / 360., 0.85, 0.62, 1.);
        let talking = canvas(|_, _, _| {}, move |_, _, window, _| {
            if flying.is_empty() && !waiting {
                return;
            }
            window.request_animation_frame();
            for &(p0, p3, vert, t, kind) in &flying {
                let pts = cable_points(p0, p3, vert, 24);
                let at = |u: f32| -> Point<Pixels> {
                    let f = u.clamp(0.0, 1.0) * (pts.len() - 1) as f32;
                    let i = (f.floor() as usize).min(pts.len() - 2);
                    let r = f - i as f32;
                    point(pts[i].x + (pts[i + 1].x - pts[i].x) * r, pts[i].y + (pts[i + 1].y - pts[i].y) * r)
                };
                let col = if kind == 0 { talk_send } else { talk_post };
                // Travel in the first 75%, then a ring opens on the one who heard.
                let travel = (t / 0.75).min(1.0);
                let ease = 1.0 - (1.0 - travel).powi(3);
                if travel < 1.0 {
                    let mut trail = PathBuilder::stroke(px(3.));
                    let from = (ease - 0.25).max(0.0);
                    for i in 0..=16 {
                        let q = at(from + (ease - from) * i as f32 / 16.0);
                        if i == 0 { trail.move_to(q) } else { trail.line_to(q) }
                    }
                    if let Ok(path) = trail.build() {
                        let mut c = col;
                        c.a = 0.55;
                        window.paint_path(path, c);
                    }
                    let q = at(ease);
                    let mut glow = col;
                    glow.a = 0.25;
                    window.paint_quad(gpui::fill(Bounds::new(point(q.x - px(11.), q.y - px(11.)), gpui::size(px(22.), px(22.))), glow).corner_radii(px(11.)));
                    window.paint_quad(gpui::fill(Bounds::new(point(q.x - px(6.), q.y - px(6.)), gpui::size(px(12.), px(12.))), col).corner_radii(px(6.)));
                } else {
                    let r = (t - 0.75) / 0.25;
                    let rad = 6.0 + 26.0 * r;
                    let mut c = col;
                    c.a = 0.6 * (1.0 - r);
                    window.paint_quad(gpui::outline(Bounds::new(point(p3.x - px(rad), p3.y - px(rad)), gpui::size(px(rad * 2.), px(rad * 2.))), c, gpui::BorderStyle::Solid).corner_radii(px(rad)));
                }
            }
        })
        .absolute()
        .size_full();
        let mut agent_line = theme::accent();
        agent_line.a = 0.75;
        let mut chan_line = talk_post;
        chan_line.a = 0.6;
        let item_line = theme::wash(0.28);
        // The cable being pulled out of a port, and what the pen drew.
        let pulling: Option<(Point<Pixels>, Point<Pixels>)> = match &self.drag {
            Some(Drag::Cable { from, at }) => self.board_rect(wi, *from).map(|r| (point(r.origin.x + r.size.width, r.center().y), *at)),
            _ => None,
        };
        let strokes: Vec<(Vec<Point<Pixels>>, Hsla, f32)> = if bd.hidden.contains(&"drawings") { vec![] } else { bd.strokes.iter().map(|s| (s.pts.clone(), ink_color(s.color), INK_SIZES[s.size.min(INK_SIZES.len() - 1)])).collect() };
        let links = canvas(|_, _, _| {}, move |_, _, window, _| {
            for &(p0, p3, vert, kind) in &segs {
                let col = match kind {
                    0 => agent_line,
                    1 => chan_line,
                    _ => item_line,
                };
                let mut b = PathBuilder::stroke(px(if kind == 2 { 1.5 } else { 2.2 }));
                for (i, q) in cable_points(p0, p3, vert, 40).into_iter().enumerate() {
                    if i == 0 { b.move_to(q) } else { b.line_to(q) }
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, col);
                }
                for p in [p0, p3] {
                    window.paint_quad(gpui::fill(Bounds::new(point(p.x - px(4.5), p.y - px(4.5)), gpui::size(px(9.), px(9.))), col).corner_radii(px(4.5)));
                }
            }
            if let Some((p0, p3)) = pulling {
                let mut b = PathBuilder::stroke(px(2.2));
                for (i, q) in cable_points(p0, p3, false, 32).into_iter().enumerate() {
                    if i == 0 { b.move_to(q) } else { b.line_to(q) }
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, agent_line);
                }
                window.paint_quad(gpui::fill(Bounds::new(point(p3.x - px(6.), p3.y - px(6.)), gpui::size(px(12.), px(12.))), agent_line).corner_radii(px(6.)));
            }
            for (st, ink, w) in &strokes {
                if st.len() < 2 {
                    continue;
                }
                let ink = *ink;
                let mut b = PathBuilder::stroke(px(w * k.max(0.6)));
                for (i, q) in st.iter().enumerate() {
                    if i == 0 { b.move_to(*q) } else { b.line_to(*q) }
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, ink);
                }
            }
        })
        .absolute()
        .size_full();

        let note_bg = if theme::paper() { gpui::hsla(48. / 360., 0.9, 0.86, 1.) } else { gpui::hsla(40. / 360., 0.32, 0.15, 1.) };
        let editing = self.editing.as_ref().filter(|e| e.2 == EditKind::Text).map(|e| (e.0, e.1.clone()));
        let mut frames: Vec<gpui::AnyElement> = vec![];
        let mut items: Vec<gpui::AnyElement> = vec![];
        for (n, it) in bd.items.iter().enumerate() {
            if !bd.shows(&it.kind) {
                continue;
            }
            let (id, b) = (it.id, it.b);
            let left = b.origin.x - c.origin.x;
            let top = b.origin.y - c.origin.y;
            let edit_here = editing.as_ref().filter(|e| e.0 == id).map(|e| e.1.clone());
            if let CKind::Frame(title, hue) = &it.kind {
                let h = hue / 360.;
                let title_el: gpui::AnyElement = match &edit_here {
                    Some(buf) => field_text_sel(buf, "Nome desta parte", true, 13., false).into_any_element(),
                    None => div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(if title.is_empty() { "Parte do pipeline".to_string() } else { title.clone() }).into_any_element(),
                };
                frames.push(
                    div()
                        .id(("bframe", n))
                        .absolute()
                        .left(left)
                        .top(top)
                        .w(b.size.width)
                        .h(b.size.height)
                        .rounded(px(16.))
                        .bg(gpui::hsla(h, 0.55, 0.55, 0.06))
                        .border_1()
                        .border_color(gpui::hsla(h, 0.6, 0.62, 0.45))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(wi) = this.cur_ws() {
                                this.workspaces[wi].board.menu = Some((ev.position, Some(id)));
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .id(("bframe-t", n))
                                .absolute()
                                .top(px(-15.))
                                .left(px(14.))
                                .h(px(30.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded_full()
                                .cursor_grab()
                                .bg(gpui::hsla(h, 0.5, 0.2, 1.))
                                .border_1()
                                .border_color(gpui::hsla(h, 0.6, 0.62, 0.7))
                                .text_color(gpui::hsla(h, 0.8, 0.85, 1.))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    if ev.click_count >= 2 {
                                        return this.start_edit(id, EditKind::Text, cx);
                                    }
                                    this.drag = Some(Drag::Item { id, grab: ev.position - b.origin });
                                    cx.notify();
                                }))
                                .child(div().size(px(7.)).rounded_full().bg(gpui::hsla(h, 0.8, 0.65, 1.)))
                                .child(title_el),
                        )
                        .child(
                            div()
                                .id(("bframe-s", n))
                                .absolute()
                                .bottom_0()
                                .right_0()
                                .size(px(22.))
                                .cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.drag = Some(Drag::ItemSize { id, start: ev.position, from: b.size });
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                );
                continue;
            }
            let group: SharedString = format!("bi{id}").into();
            let file = match &it.kind {
                CKind::Image(p) | CKind::Video(p, _) => Some(p.clone()),
                _ => None,
            };
            let chan = match &it.kind {
                CKind::Channel(nm) => Some(nm.clone()),
                _ => None,
            };
            let is_note = matches!(it.kind, CKind::Note(_));
            let body: gpui::AnyElement = match &it.kind {
                CKind::Note(t) => match &edit_here {
                    Some(buf) => div().p(px(12.)).child(field_text_sel(buf, "Escreva a nota", true, 13.5, false)).into_any_element(),
                    None => div().p(px(12.)).pr(px(26.)).text_size(px(13.5)).line_height(px(19.)).text_color(theme::text()).child(t.clone()).into_any_element(),
                },
                CKind::Image(p) => gpui::img(p.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
                CKind::Video(p, still) => {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
                    div()
                        .relative()
                        .size_full()
                        .child(gpui::img(still.clone()).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Cover))
                        .child(div().absolute().size_full().flex().items_center().justify_center().child(div().size(px(44.)).rounded_full().bg(gpui::hsla(0., 0., 0., 0.55)).flex().items_center().justify_center().child(icon("play", 18., gpui::white()))))
                        .child(div().absolute().bottom_0().left_0().right_0().px(px(10.)).py(px(6.)).bg(gpui::hsla(0., 0., 0., 0.55)).text_size(px(11.5)).text_color(gpui::white()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(name))
                        .into_any_element()
                }
                CKind::Channel(nm) => {
                    let g = groups.iter().find(|g| &g.0 == nm);
                    let count = g.map(|g| g.1.len()).unwrap_or(0);
                    let topic = g.map(|g| g.2.clone()).unwrap_or_default();
                    let last = g.and_then(|g| g.3.clone());
                    div()
                        .size_full()
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(icon("hash", ICON, talk_post))
                                .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(nm.clone()))
                                .child(div().text_size(px(11.5)).text_color(theme::text_faint()).child(format!("· {count} no canal"))),
                        )
                        .children((!topic.is_empty()).then(|| div().text_size(px(11.5)).text_color(theme::text_dim()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(topic)))
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(theme::text_soft())
                                .overflow_hidden()
                                .child(match last {
                                    Some((who, text)) => format!("{who}: {}", text.chars().take(120).collect::<String>()),
                                    None => "Sem mensagens. Puxe um cabo até aqui pra entrar.".into(),
                                }),
                        )
                        .into_any_element()
                }
                CKind::Frame(..) => div().into_any_element(),
            };
            let port = |pid: (&'static str, usize), cx: &mut Context<Self>| {
                div()
                    .id(pid)
                    .absolute()
                    .right(px(-7.))
                    .top(b.size.height / 2.0 - px(7.))
                    .size(px(14.))
                    .rounded_full()
                    .cursor_crosshair()
                    .bg(theme::accent())
                    .border_2()
                    .border_color(gpui::black())
                    .opacity(0.0)
                    .group_hover(group.clone(), |s| s.opacity(1.0))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.drag = Some(Drag::Cable { from: id, at: ev.position });
                        cx.notify();
                    }))
            };
            let port_el = port(("bport", n), cx);
            items.push(
                div()
                    .id(("bitem", n))
                    .group(group.clone())
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(b.size.width)
                    .h(b.size.height)
                    .child(
                        div()
                            .size_full()
                            .rounded(px(12.))
                            .overflow_hidden()
                            .bg(if is_note { note_bg } else if chan.is_some() { gpui::hsla(210. / 360., 0.35, 0.10, 1.) } else { gpui::hsla(0., 0., 0., 1.) })
                            .border_1()
                            .border_color(if chan.is_some() { chan_line } else { theme::float_border() })
                            .child(body),
                    )
                    .on_mouse_down(MouseButton::Left, cx.listener({
                        let chan = chan.clone();
                        move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if let Some(wi) = this.cur_ws() {
                                this.workspaces[wi].board.menu = None;
                            }
                            if ev.click_count >= 2 {
                                if let Some(f) = &file {
                                    let _ = std::process::Command::new("open").arg(f).spawn();
                                } else if let Some(nm) = &chan {
                                    let gi = this.team.lock().ok().and_then(|r| r.groups.iter().position(|g| &g.name == nm));
                                    if let Some(gi) = gi {
                                        this.run(Action::ChanOpen(gi), window, cx);
                                    }
                                } else if is_note {
                                    this.start_edit(id, EditKind::Text, cx);
                                }
                                return;
                            }
                            this.drag = Some(Drag::Item { id, grab: ev.position - b.origin });
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(wi) = this.cur_ws() {
                            this.workspaces[wi].board.menu = Some((ev.position, Some(id)));
                        }
                        cx.notify();
                    }))
                    .child(port_el)
                    .when(chan.is_none(), |d| {
                        d.child(
                            div()
                                .id(("bx", n))
                                .absolute()
                                .top(px(6.))
                                .right(px(6.))
                                .size(px(20.))
                                .rounded_full()
                                .cursor_pointer()
                                .bg(gpui::hsla(0., 0., 0., 0.5))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(0.0)
                                .group_hover(group.clone(), |s| s.opacity(1.0))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.board_remove(id, cx);
                                }))
                                .child(icon("x", 11., gpui::white())),
                        )
                    })
                    .child(
                        div()
                            .id(("bs", n))
                            .absolute()
                            .bottom_0()
                            .right_0()
                            .size(px(16.))
                            .cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.drag = Some(Drag::ItemSize { id, start: ev.position, from: b.size });
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        let cards: Vec<Bounds<Pixels>> = floats.iter().map(|f| f.1).collect();
        let cards2 = cards.clone();
        let pen = bd.pen;
        let eraser = bd.eraser;
        div()
            .id("board")
            .absolute()
            .left(c.origin.x)
            .top(c.origin.y)
            .w(c.size.width)
            .h(c.size.height)
            .overflow_hidden()
            .rounded(px(12.))
            .when(pen, |d| d.cursor_crosshair())
            .when(eraser, |d| d.cursor_pointer())
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                // A click on a terminal card is the terminal's.
                if cards.iter().any(|b| b.contains(&ev.position)) {
                    return;
                }
                let Some(wi) = this.cur_ws() else { return };
                let bd = &mut this.workspaces[wi].board;
                if bd.menu.take().is_some() || bd.linking.take().is_some() {
                    return cx.notify();
                }
                if this.editing.as_ref().is_some_and(|e| matches!(e.2, EditKind::Text | EditKind::Role | EditKind::NewAgent)) {
                    this.commit_edit();
                }
                let bd = &mut this.workspaces[wi].board;
                if bd.eraser {
                    this.board_erase(ev.position);
                    this.drag = Some(Drag::Erase);
                } else if bd.pen {
                    let (color, size) = (bd.pen_color, bd.pen_size);
                    bd.strokes.push(Ink { pts: vec![ev.position], color, size });
                    this.drag = Some(Drag::Ink);
                } else {
                    this.drag = Some(Drag::Pan { last: ev.position });
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if cards2.iter().any(|b| b.contains(&ev.position)) {
                    return;
                }
                if let Some(wi) = this.cur_ws() {
                    this.workspaces[wi].board.menu = Some((ev.position, None));
                }
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, window, cx| {
                let d = ev.delta.pixel_delta(px(18.));
                // ⌘ or ⌃ + scroll: zoom (the trackpad's pinch comes through web::take_pinch).
                if ev.modifiers.platform || ev.modifiers.control {
                    let f = (f32::from(d.y) * 0.004).exp();
                    return this.board_zoom(window.mouse_position(), f, cx);
                }
                this.pan(d, cx);
            }))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::drop_fill()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let at = window.mouse_position();
                for (k, p) in paths.paths().iter().enumerate() {
                    let off = px(k as f32 * 24.);
                    this.board_add(board_kind(p), None, Some(point(at.x + off, at.y + off)), cx);
                }
            }))
            .child(grid)
            .children(frames)
            .child(links)
            .child(talking)
            .children(items)
            .into_any_element()
    }

    /// Over the cards, still inside the board: the tool bar (zoom, fit, organize, pen, new
    /// agent), the right-click menu and the new agent's role field.
    fn render_board_ui(&self, wi: usize, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let c = self.content;
        let bd = &self.workspaces[wi].board;
        let k = bd.k();
        let mut out: Vec<gpui::AnyElement> = vec![];
        let tool = |id: &'static str, ic: &'static str, label: Option<&'static str>, on: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(if label.is_some() { 10. } else { 7. }))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(9.))
                .cursor_pointer()
                .when(on, |d| d.bg(theme::menu_selected()))
                .hover(|s| s.bg(theme::menu_hover()))
                .child(icon(ic, ICON_SM, if on { theme::accent() } else { theme::icon() }))
                .children(label.map(|l| div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::text_soft()).child(l)))
        };
        let center = c.center();
        let sep = || div().w(px(1.)).h(px(18.)).mx(px(3.)).bg(theme::hairline());
        let bar = div()
            .id("board-bar")
            .occlude()
            .absolute()
            .bottom(px(14.))
            .left(c.origin.x + c.size.width / 2.0 - px(300.))
            .w(px(600.))
            .flex()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(4.))
                    .rounded(px(13.))
                    .bg(theme::pill_bg())
                    .border_1()
                    .border_color(theme::pill_border())
                    .shadow_lg()
                    .child(tool("bb-out", "minus", None, false).on_click(cx.listener(move |this, _, _, cx| this.board_zoom(center, 1.0 / 1.2, cx))))
                    .child(
                        div()
                            .id("bb-pct")
                            .w(px(46.))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(9.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::menu_hover()))
                            .text_size(px(12.))
                            .text_color(theme::text_soft())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let k = this.cur_ws().map(|w| this.workspaces[w].board.k()).unwrap_or(1.0);
                                this.board_zoom(center, 1.0 / k, cx)
                            }))
                            .child(format!("{:.0}%", k * 100.0)),
                    )
                    .child(tool("bb-in", "plus", None, false).on_click(cx.listener(move |this, _, _, cx| this.board_zoom(center, 1.2, cx))))
                    .child(sep())
                    .child(tool("bb-fit", "maximize", Some("Ver tudo"), false).on_click(cx.listener(|this, _, _, cx| this.board_fit(cx))))
                    .child(tool("bb-org", "layers", Some("Organizar"), false).on_click(cx.listener(|this, _, _, cx| this.board_arrange(cx))))
                    .child(tool("bb-pen", "pencil", Some("Desenhar"), bd.pen).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(wi) = this.cur_ws() {
                            let b = &mut this.workspaces[wi].board;
                            b.pen = !b.pen;
                            b.eraser = false;
                        }
                        cx.notify();
                    })))
                    // The pen on: its colors and three thicknesses.
                    .when(bd.pen, |mut d| {
                        for (i, _) in INK_COLORS.iter().enumerate() {
                            let on = bd.pen_color == i;
                            d = d.child(
                                div()
                                    .id(("bb-ink", i))
                                    .size(px(22.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(11.))
                                    .cursor_pointer()
                                    .when(on, |d| d.border_2().border_color(theme::accent()))
                                    .hover(|s| s.bg(theme::menu_hover()))
                                    .child(div().size(px(14.)).rounded(px(7.)).bg(ink_color(i)).border_1().border_color(theme::wash(0.25)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(wi) = this.cur_ws() {
                                            let b = &mut this.workspaces[wi].board;
                                            b.pen_color = i;
                                            b.pen = true;
                                            b.eraser = false;
                                        }
                                        cx.notify();
                                    })),
                            );
                        }
                        let sz = bd.pen_size;
                        d.child(
                            div()
                                .id("bb-size")
                                .size(px(30.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(9.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::menu_hover()))
                                .child(div().w(px(16.)).h(px(INK_SIZES[sz.min(2)].max(1.5))).rounded(px(3.)).bg(ink_color(bd.pen_color)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(wi) = this.cur_ws() {
                                        let b = &mut this.workspaces[wi].board;
                                        b.pen_size = (b.pen_size + 1) % INK_SIZES.len();
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    // With something drawn: the eraser (drag over a line) and undo the last line.
                    .when(!bd.strokes.is_empty() || bd.eraser, |d| {
                        d.child(tool("bb-erase", "eraser", None, bd.eraser).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(wi) = this.cur_ws() {
                                let b = &mut this.workspaces[wi].board;
                                b.eraser = !b.eraser;
                                b.pen = false;
                            }
                            cx.notify();
                        })))
                        .child(tool("bb-undo", "undo", None, false).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(wi) = this.cur_ws() {
                                let b = &mut this.workspaces[wi].board;
                                b.strokes.pop();
                                if b.strokes.is_empty() {
                                    b.eraser = false;
                                }
                            }
                            cx.notify();
                        })))
                    })
                    .child(sep())
                    .child(tool("bb-new", "user-plus", Some("Agente"), false).on_click(cx.listener(move |this, _, _, cx| {
                        let at = point(center.x - px(120.), center.y - px(60.));
                        this.board_ask_agent(at, cx);
                    }))),
            );
        out.push(bar.into_any_element());

        // The new agent's role, where it will open.
        if let (Some(at), Some((_, buf, EditKind::NewAgent))) = (bd.ask_at, self.editing.as_ref()) {
            out.push(
                div()
                    .id("ask-agent")
                    .occlude()
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .w(px(360.))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(14.))
                    .bg(theme::pill_bg())
                    .border_1()
                    .border_color(theme::accent())
                    .shadow_lg()
                    .child(div().flex().items_center().gap(px(8.)).child(icon("claude", ICON, theme::accent())).child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child("Novo agente: o que ele faz?")))
                    .child(div().h(px(32.)).px(px(10.)).flex().items_center().rounded(px(8.)).bg(theme::wash(0.06)).child(field_text_sel(buf, "ex.: líder do vídeo, cria o roteiro e chama o time", true, 13., false)))
                    .child(div().text_size(px(11.5)).text_color(theme::text_faint()).child("Enter abre o Claude já sabendo disso · Esc cancela"))
                    .into_any_element(),
            );
        }

        // The right-click menu.
        if let Some((at, target)) = bd.menu {
            let is_pane = target.is_some_and(|t| t < ITEM_BASE);
            let item = target.filter(|&t| t >= ITEM_BASE).and_then(|t| bd.items.iter().find(|i| i.id == t));
            let mut rows: Vec<(&'static str, &'static str, BoardCmd)> = vec![];
            match (target, item) {
                (Some(t), _) if is_pane => {
                    rows.push(("Papel / o que ele faz…", "tag", BoardCmd::Role(t)));
                    rows.push(("Renomear", "pencil", BoardCmd::Rename(t)));
                    rows.push(("Desligar todos os cabos", "link", BoardCmd::Uncable(t)));
                    rows.push(("Nota embaixo dele", "notes", BoardCmd::NoteNear(t)));
                    rows.push(("Fechar", "x", BoardCmd::Close(t)));
                }
                (Some(t), Some(it)) => match &it.kind {
                    CKind::Note(_) => {
                        rows.push(("Editar nota", "pencil", BoardCmd::Edit(t)));
                        rows.push(("Remover", "trash", BoardCmd::Remove(t)));
                    }
                    CKind::Frame(..) => {
                        rows.push(("Renomear esta parte", "pencil", BoardCmd::Edit(t)));
                        rows.push(("Trocar a cor", "sparkle", BoardCmd::Hue(t)));
                        rows.push(("Remover (os cards ficam)", "trash", BoardCmd::Remove(t)));
                    }
                    CKind::Channel(_) => {
                        rows.push(("Abrir o canal", "hash", BoardCmd::Open(t)));
                        rows.push(("Tirar do canvas", "x", BoardCmd::Remove(t)));
                    }
                    _ => {
                        rows.push(("Abrir", "external", BoardCmd::Open(t)));
                        rows.push(("Remover", "trash", BoardCmd::Remove(t)));
                    }
                },
                _ => {
                    rows.push(("Novo agente (Claude)…", "claude", BoardCmd::NewAgent));
                    rows.push(("Novo terminal", "terminal", BoardCmd::NewTerm));
                    rows.push(("Novo browser", "globe", BoardCmd::NewWeb));
                    rows.push(("Nota", "notes", BoardCmd::Note));
                    rows.push(("Parte do pipeline", "columns", BoardCmd::Frame));
                    rows.push(("Novo canal", "hash", BoardCmd::NewChan));
                    rows.push(("Organizar em hierarquia", "layers", BoardCmd::Arrange));
                    rows.push(("Ver tudo", "maximize", BoardCmd::Fit));
                    if !bd.strokes.is_empty() {
                        rows.push(("Apagar os desenhos", "trash", BoardCmd::ClearInk));
                    }
                    let has = |g: &str| bd.items.iter().any(|i| ckind_group(&i.kind) == g) || (g == "drawings" && !bd.strokes.is_empty());
                    for (g, show, hide) in [("images", "Mostrar imagens", "Esconder imagens"), ("videos", "Mostrar vídeos", "Esconder vídeos"), ("notes", "Mostrar notas", "Esconder notas"), ("drawings", "Mostrar desenhos", "Esconder desenhos")] {
                        let off = bd.hidden.contains(&g);
                        if off || has(g) {
                            rows.push((if off { show } else { hide }, if off { "eye" } else { "eye-off" }, BoardCmd::Toggle(g)));
                        }
                    }
                }
            }
            let h = rows.len() as f32 * 30.0 + 10.0;
            let x = at.x.min(c.origin.x + c.size.width - px(236.));
            let y = at.y.min(c.origin.y + c.size.height - px(h + 6.));
            let mut menu = div()
                .id("board-menu")
                .occlude()
                .absolute()
                .left(x)
                .top(y)
                .w(px(230.))
                .p(px(5.))
                .flex()
                .flex_col()
                .rounded(px(12.))
                .bg(theme::pill_bg())
                .border_1()
                .border_color(theme::pill_border())
                .shadow_lg();
            for (n, (label, ic, cmd)) in rows.into_iter().enumerate() {
                menu = menu.child(
                    div()
                        .id(("bm", n))
                        .h(px(30.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::menu_hover()))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.board_cmd(cmd.clone(), at, window, cx);
                        }))
                        .child(icon(ic, ICON_SM, theme::icon()))
                        .child(div().text_size(px(12.8)).text_color(theme::text()).child(label)),
                );
            }
            // Anywhere else closes it.
            out.push(
                div()
                    .id("board-menu-off")
                    .absolute()
                    .size_full()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(wi) = this.cur_ws() {
                            this.workspaces[wi].board.menu = None;
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(wi) = this.cur_ws() {
                            this.workspaces[wi].board.menu = None;
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            out.push(menu.into_any_element());
        }
        out
    }

    /// Canvas › Novo agente: asks for its role right where it will open.
    fn board_ask_agent(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        self.workspaces[wi].board.menu = None;
        self.workspaces[wi].board.ask_at = Some(at);
        self.start_edit(u64::MAX - 1, EditKind::NewAgent, cx);
    }

    fn board_cmd(&mut self, cmd: BoardCmd, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wi) = self.cur_ws() else { return };
        self.workspaces[wi].board.menu = None;
        match cmd {
            BoardCmd::NewAgent => self.board_ask_agent(at, cx),
            BoardCmd::NewTerm => {
                self.workspaces[wi].board.ask_at = Some(at);
                let cwd = self.active_cwd(cx);
                let id = self.spawn_term(cwd, None, window, cx);
                self.place(id, None, window, cx);
            }
            BoardCmd::NewWeb => {
                if let Some(wv) = WebView::new(window, "about:blank") {
                    let id = self.fresh_id();
                    self.sessions.push(Session { id, ws: 0, kind: Kind::Web(wv), agent: None, seen_agent: false, name: None, was_busy: false, busy_since: None, attention: false, shots: vec![], dismissed: vec![], strip: true, scanned: Instant::now(), role: None, _sub: None });
                    self.workspaces[wi].board.ask_at = Some(at);
                    self.place(id, None, window, cx);
                    self.start_edit(id, EditKind::Url, cx);
                }
            }
            BoardCmd::Note => {
                if let Some(id) = self.board_add(CKind::Note(String::new()), None, Some(at + point(px(130.), px(40.))), cx) {
                    self.start_edit(id, EditKind::Text, cx);
                }
            }
            BoardCmd::NoteNear(p) => {
                if let Some(id) = self.board_add(CKind::Note(String::new()), Some(p), None, cx) {
                    self.start_edit(id, EditKind::Text, cx);
                }
            }
            BoardCmd::Frame => {
                let n = self.workspaces[wi].board.items.iter().filter(|i| matches!(i.kind, CKind::Frame(..))).count();
                let hue = [28., 200., 140., 280., 50., 330.][n % 6];
                let k = self.workspaces[wi].board.k();
                if let Some(id) = self.board_add(CKind::Frame(String::new(), hue), None, Some(at + point(px(280. * k), px(190. * k))), cx) {
                    self.start_edit(id, EditKind::Text, cx);
                }
            }
            BoardCmd::NewChan => {
                let name = crate::team::create(&self.team, "pipeline");
                self.board_channels();
                if let Some(id) = self.board_chan_id(wi, &name) {
                    if let Some(it) = self.workspaces[wi].board.items.iter_mut().find(|i| i.id == id) {
                        it.b.origin = at;
                    }
                }
            }
            BoardCmd::Arrange => self.board_arrange(cx),
            BoardCmd::Fit => self.board_fit(cx),
            BoardCmd::ClearInk => self.workspaces[wi].board.strokes.clear(),
            BoardCmd::Toggle(g) => {
                let h = &mut self.workspaces[wi].board.hidden;
                if h.contains(&g) { h.retain(|x| *x != g) } else { h.push(g) }
            }
            BoardCmd::Role(t) => self.start_edit(t, EditKind::Role, cx),
            BoardCmd::Rename(t) => {
                self.select(t, window, cx);
                self.start_edit(t, EditKind::Name, cx);
            }
            BoardCmd::Uncable(t) => self.workspaces[wi].board.links.retain(|l| l.0 != t && l.1 != t),
            BoardCmd::Close(t) => self.close(t, window, cx),
            BoardCmd::Edit(t) => self.start_edit(t, EditKind::Text, cx),
            BoardCmd::Hue(t) => {
                if let Some(it) = self.workspaces[wi].board.items.iter_mut().find(|i| i.id == t) {
                    if let CKind::Frame(_, h) = &mut it.kind {
                        *h = (*h + 60.0) % 360.0;
                    }
                }
            }
            BoardCmd::Open(t) => {
                let it = self.workspaces[wi].board.items.iter().find(|i| i.id == t).map(|i| i.kind.clone());
                match it {
                    Some(CKind::Image(p)) | Some(CKind::Video(p, _)) => {
                        let _ = std::process::Command::new("open").arg(p).spawn();
                    }
                    Some(CKind::Channel(nm)) => {
                        let gi = self.team.lock().ok().and_then(|r| r.groups.iter().position(|g| g.name == nm));
                        if let Some(gi) = gi {
                            self.run(Action::ChanOpen(gi), window, cx);
                        }
                    }
                    _ => {}
                }
            }
            BoardCmd::Remove(t) => self.board_remove(t, cx),
        }
        cx.notify();
    }

    /// Linking: every card lights up; the one you click gets (or loses) the line.
    fn render_link_targets(&self, wi: usize, src: u64, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let w = &self.workspaces[wi];
        let targets: Vec<(u64, Bounds<Pixels>)> = w.floats.iter().filter(|f| !f.minimized).map(|f| (f.id, f.b)).chain(w.board.items.iter().map(|i| (i.id, i.b))).collect();
        let mut tint = theme::blue();
        tint.a = 0.10;
        targets
            .into_iter()
            .enumerate()
            .map(|(k, (id, b))| {
                let is_src = id == src;
                let linked = w.board.links.iter().any(|l| *l == (src, id) || *l == (id, src));
                let label = if is_src { "cancelar" } else if linked { "desligar" } else { "ligar aqui" };
                div()
                    .id(("lt", k))
                    .absolute()
                    .left(b.origin.x)
                    .top(b.origin.y)
                    .w(b.size.width)
                    .h(b.size.height)
                    .rounded(px(12.))
                    .border_2()
                    .border_color(theme::blue())
                    .bg(tint)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if is_src {
                            if let Some(wi) = this.cur_ws() {
                                this.workspaces[wi].board.linking = None;
                            }
                            cx.notify();
                        } else {
                            this.toggle_link(src, id, cx);
                        }
                    }))
                    .child(div().px(px(12.)).h(px(28.)).flex().items_center().rounded_full().bg(theme::blue()).text_color(gpui::white()).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(label))
                    .into_any_element()
            })
            .collect()
    }

    /// Browser mode's top: the way back, the tabs and one + for a new tab.
    fn render_browse_bar(&self, wi: usize, cur: u64, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut row = div()
            .id("b-bar")
            .absolute()
            .left(px(84.))
            .top(px(9.))
            .right(px(16.))
            .h(px(30.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .id("b-exit")
                    .occlude()
                    .h(px(28.))
                    .pl(px(8.))
                    .pr(px(10.))
                    .mr(px(6.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(theme::text_dim())
                    .hover(|s| s.bg(theme::hover_row()).text_color(theme::text()))
                    .active(|s| s.bg(theme::press_row()))
                    .child(icon("arrow-left", ICON, theme::icon()))
                    .child("Terminal")
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_browse(cur, window, cx))),
            );
        for id in self.browse_tabs(wi) {
            let on = id == cur;
            let title = self.session(id).map(|s| s.title(cx)).unwrap_or_default();
            let n = id as usize;
            let group: SharedString = format!("btab-{id}").into();
            row = row.child(
                div()
                    .id(("b-tab", n))
                    .occlude()
                    .group(group.clone())
                    .h(px(28.))
                    .flex_1()
                    .min_w(px(70.))
                    .max_w(px(230.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::wash(0.10)))
                    .when(!on, |d| d.hover(|s| s.bg(theme::hover_row())))
                    .child(icon("globe", 13., if on { theme::blue() } else { theme::text_faint() }))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(if on { theme::text() } else { theme::text_dim() }).child(title))
                    .child(
                        div().flex_none().opacity(if on { 1.0 } else { 0.0 }).group_hover(group, |s| s.opacity(1.0)).child(head_button(("b-x", n), "x", theme::icon()).on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close(id, window, cx);
                        }))),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.session(id).is_some() {
                            this.browse_tab(id, window, cx);
                        }
                    })),
            );
        }
        row.child(div().id("b-new-w").occlude().flex_none().child(head_button(("b-new", 0), "plus", theme::icon()).on_click(cx.listener(|this, _, window, cx| this.open_browser(window, cx)))))
            .into_any_element()
    }

    /// Photo background: the picture fills the window under a light veil; the sidebar
    /// gets a dark rounded sheet of its own (its native glass would show the desktop).
    fn render_photo(&self, side: Option<Bounds<Pixels>>) -> Vec<gpui::AnyElement> {
        let mut v = vec![
            gpui::img(PathBuf::from(&self.config.photo)).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Cover).into_any_element(),
            div().absolute().top_0().left_0().size_full().bg(gpui::hsla(0., 0., 0., 0.32)).into_any_element(),
        ];
        if let Some(b) = side {
            v.push(
                div()
                    .absolute()
                    .left(b.origin.x)
                    .top(b.origin.y)
                    .w(b.size.width)
                    .h(b.size.height)
                    .rounded(px(SIDEBAR_R))
                    .bg(gpui::hsla(0., 0., 0.05, 0.62))
                    .border_1()
                    .border_color(gpui::hsla(0., 0., 1., 0.12))
                    .into_any_element(),
            );
        }
        v
    }

    /// Where each tab of workspace `wi` wants to sit: (the tabs, one tab's width, how far
    /// the strip is scrolled so the one you're on shows). All tabs share the width, Safari style.
    fn tab_layout(&self, wi: usize) -> (Vec<u64>, f32, f32) {
        let ids = self.workspaces[wi].order();
        let aw = f32::from(self.tab_area.get().size.width);
        let n = ids.len().max(1) as f32;
        let w = self.tab_freeze.unwrap_or((aw / n).max(72.0));
        let total = w * ids.len() as f32;
        let scroll = if total > aw {
            let i = ids.iter().position(|&x| x == self.active).unwrap_or(0) as f32;
            (i * w + w / 2.0 - aw / 2.0).clamp(0.0, total - aw)
        } else {
            0.0
        };
        (ids, w, scroll)
    }

    /// Panes glide toward where the layout wants them (no bounce, about 0.3 s: Apple's "smooth"
    /// spring); a new one fades and grows in. Terminals keep their grid until they land.
    fn step_panes(&mut self, panes: &mut Vec<(u64, Bounds<Pixels>)>, window: &mut Window) -> std::collections::HashMap<u64, f32> {
        let now = Instant::now();
        let dt = now.duration_since(self.pane_frame).as_secs_f32().clamp(0.0, 0.05);
        self.pane_frame = now;
        let key = (self.cur_ws().map(|w| self.workspaces[w].id), self.content);
        // Dragging a divider, another workspace, a resized window: follow at once.
        let snap = key != self.pane_key || matches!(self.drag, Some(Drag::Divider { .. }) | Some(Drag::Pane { .. }) | Some(Drag::Row { .. })) || self.board_on();
        self.pane_key = key;
        let fresh = self.pane_anim.is_empty();
        // Gone since last frame and not just moved elsewhere: leave a ghost to fade.
        for (&id, &(b, _)) in &self.pane_anim {
            if !panes.iter().any(|p| p.0 == id) && self.session(id).is_none() && !snap {
                self.pane_ghosts.push((b, now));
            }
        }
        let k = 1.0 - (-dt * 15.0).exp();
        let mut moving = false;
        let mut alpha = std::collections::HashMap::new();
        let mut next = std::collections::HashMap::new();
        for p in panes.iter_mut() {
            let (id, t) = (p.0, p.1);
            let start = || {
                let (dw, dh) = (t.size.width * 0.03, t.size.height * 0.03);
                (Bounds::new(point(t.origin.x + dw, t.origin.y + dh), gpui::size(t.size.width - dw * 2.0, t.size.height - dh * 2.0)), 0.0)
            };
            let (cur, a) = if snap || fresh { (t, 1.0) } else { self.pane_anim.get(&id).copied().unwrap_or_else(start) };
            let lerp = |a: Pixels, b: Pixels| a + (b - a) * k;
            let mut nb = Bounds::new(point(lerp(cur.origin.x, t.origin.x), lerp(cur.origin.y, t.origin.y)), gpui::size(lerp(cur.size.width, t.size.width), lerp(cur.size.height, t.size.height)));
            let mut na = a + (1.0 - a) * (1.0 - (-dt * 18.0).exp());
            let off = [nb.origin.x - t.origin.x, nb.origin.y - t.origin.y, nb.size.width - t.size.width, nb.size.height - t.size.height].iter().any(|d| f32::from(*d).abs() > 0.5);
            if off || na < 0.99 {
                moving = true;
            } else {
                nb = t;
                na = 1.0;
            }
            p.1 = nb;
            alpha.insert(id, na);
            next.insert(id, (nb, na));
        }
        self.pane_anim = next;
        crate::terminal::hold_resize(moving);
        if moving {
            window.request_animation_frame();
        }
        alpha
    }

    /// Moves every tab a step toward its place (the held one sits under the mouse).
    fn step_tabs(&mut self, window: &mut Window) {
        let now = Instant::now();
        let dt = now.duration_since(self.tab_frame).as_secs_f32().clamp(0.0, 0.05);
        self.tab_frame = now;
        let Some(wi) = self.cur_ws() else { return };
        let a = self.tab_area.get();
        let aw = f32::from(a.size.width);
        if aw < 1.0 {
            return;
        }
        let (ids, w, scroll) = self.tab_layout(wi);
        let k = 1.0 - (-dt * 18.0).exp();
        let held = match &self.drag {
            Some(Drag::Tab { id, grab, at, moved: true, .. }) => Some((*id, f32::from(at.x - a.origin.x - *grab).clamp(0.0, (aw - w).max(0.0)))),
            _ => None,
        };
        // A whole new set (start, another workspace): no growing in, they're just there.
        let fresh = !ids.iter().any(|id| self.tab_anim.contains_key(id));
        self.tab_anim.retain(|id, _| ids.contains(id));
        let mut busy = false;
        for (i, &id) in ids.iter().enumerate() {
            let tx = i as f32 * w - scroll;
            if let Some((_, hx)) = held.filter(|h| h.0 == id) {
                let e = self.tab_anim.entry(id).or_insert((hx, w));
                e.0 = hx;
                e.1 += (w - e.1) * k;
                continue;
            }
            let e = self.tab_anim.entry(id).or_insert((tx, if fresh { w } else { 0.0 }));
            e.0 += (tx - e.0) * k;
            e.1 += (w - e.1) * k;
            if (tx - e.0).abs() > 0.5 || (w - e.1).abs() > 0.5 {
                busy = true;
            } else {
                *e = (tx, w);
            }
        }
        if busy {
            window.request_animation_frame();
        }
    }

    /// The toolbar's pills, drawn in the main window over their own glass (placed in render).
    fn render_pills(&self, pills: &[(Bounds<Pixels>, usize)], window: &mut Window, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let main = window.window_handle();
        let me = cx.entity().downgrade();
        let d: Dispatch = Rc::new(move |a: Action, cx: &mut App| {
            let me = me.clone();
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| {
                    if let Some(v) = me.upgrade() {
                        v.update(cx, |v, cx| v.run(a, window, cx));
                    }
                });
            });
        });
        let out = pills
            .iter()
            .map(|&(b, slot)| {
                div()
                    .occlude()
                    .absolute()
                    .left(b.origin.x)
                    .top(b.origin.y)
                    .w(b.size.width)
                    .h(b.size.height)
                    .rounded(px(PILL_H / 2.0))
                    .when(theme::mode() == 3, |d| d.bg(gpui::hsla(0., 0., 0., 0.42)))
                    .when(self.top_solid, |d| d.bg(if theme::paper() { gpui::hsla(0., 0., 0., 0.05) } else { gpui::hsla(0., 0., 1., 0.07) }))
                    .border_1()
                    .border_color(gpui::hsla(0., 0., 1., 0.14))
                    .child(overlay_content(self, slot, d.clone(), cx))
                    .into_any_element()
            })
            .collect();
        theme::set_on_light(false);
        out
    }

    /// Whether the row of tabs shows: Safari hides it while there's a single tab.
    fn tab_row(&self) -> bool {
        self.cur_ws().is_some_and(|wi| self.workspaces[wi].order().len() > 1)
    }

    /// The address field, Safari style: the workspace on the left (a click lists the others),
    /// the pane you're on in the middle (a click opens the palette).
    fn render_address(&self, at: Bounds<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let paper = theme::paper();
        let (ink, dim) = if paper { (gpui::hsla(0., 0., 0.08, 1.), gpui::hsla(0., 0., 0.40, 1.)) } else { (theme::text(), theme::text_dim()) };
        let hover_bg = if paper { gpui::hsla(0., 0., 0., 0.05) } else { gpui::hsla(0., 0., 1., 0.07) };
        let wi = self.cur_ws();
        let name = wi.map(|i| self.workspaces[i].label.clone().unwrap_or_else(|| short(&self.workspaces[i].path))).unwrap_or_else(|| "Velvet".into());
        let grp_on = self.menu == Menu::Groups;
        let _group = div()
            .id("addr-group")
            .flex_none()
            .h(px(30.))
            .pl(px(10.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded_full()
            .cursor_pointer()
            .when(grp_on, |d| d.bg(hover_bg))
            .hover(move |s| s.bg(hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count() >= 2 {
                    // Two clicks: rename the workspace right there.
                    this.menu = Menu::None;
                    if let Some(wi) = this.cur_ws() {
                        let id = this.workspaces[wi].id;
                        this.start_edit(id, EditKind::Ws, cx);
                    }
                } else {
                    this.toggle_menu(Menu::Groups, cx);
                }
            }))
            .child(icon("folder", 15., dim))
            .child(match self.editing.as_ref().filter(|e| e.2 == EditKind::Ws && wi.is_some_and(|i| self.workspaces[i].id == e.0)) {
                Some((_, buf, _)) => div().w(px(130.)).child(field_text_sel(buf, "Name", true, 12.5, self.edit_fresh)).into_any_element(),
                None => div().max_w(px(130.)).text_size(px(12.5)).text_color(dim).whitespace_nowrap().overflow_hidden().text_ellipsis().child(name).into_any_element(),
            })
            .child(icon("chevron-down", 11., dim));
        let page = self.addr_web();
        let cur = self.session(page.unwrap_or(self.active)).map(|s| {
            let (ic, col) = s.icon();
            let glyph = if s.agent.is_none() && ic == "terminal" { duo(ic, 15., col).into_any_element() } else { icon(ic, 15., col).into_any_element() };
            // A browser shows its domain, like Safari; anything else its title.
            let t: SharedString = match &s.kind {
                Kind::Web(w) => {
                    let u = w.url();
                    let bare = u.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
                    let host = bare.split('/').next().unwrap_or("");
                    if u.starts_with("about:") || host.is_empty() { "Pesquisar ou digitar endereço".into() } else { host.to_string().into() }
                }
                _ => s.title(cx),
            };
            (glyph, t)
        });
        // The middle is a real address field: a click turns it into a text box (Safari style).
        let editing = self.editing.as_ref().filter(|e| e.0 == ADDR_EDIT).map(|e| e.1.clone());
        let mid = div()
            .id("addr-mid")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .cursor_text();
        // Browser mode: the page owns the window, so the field is its address (Safari), not tabs.
        let bm_page = page.is_some() && wi.is_some_and(|i| self.workspaces[i].browse.is_some());
        let tabs = !editing.is_some() && !bm_page && wi.is_some_and(|i| self.workspaces[i].order().len() > 1);
        let mid = match editing {
            None if tabs => {
                // Several tabs: they share the field (Safari compact); the one you're on is lit,
                // a click on it types an address, on another switches to it.
                let paper = theme::paper();
                let line = if paper { gpui::hsla(0., 0., 0., 0.12) } else { gpui::hsla(0., 0., 1., 0.10) };
                let t = self.started.elapsed().as_secs_f32();
                let cell = self.tab_area.clone();
                let mut area = div()
                    .id("tab-area")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(px(TAB_IN_H))
                    .overflow_hidden()
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        if !*h && this.tab_freeze.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .child(
                        canvas(|_, _, _| {}, move |b, _, window, _| {
                            if cell.get() != b {
                                cell.set(b);
                                window.refresh();
                            }
                        })
                        .absolute()
                        .size_full(),
                    );
                if let Some(wi) = wi {
                    let (ids, _, _) = self.tab_layout(wi);
                    let held = match &self.drag {
                        Some(Drag::Tab { id, moved: true, .. }) => Some(*id),
                        _ => None,
                    };
                    for (i, &id) in ids.iter().enumerate() {
                        let Some(&(tx, tw)) = self.tab_anim.get(&id) else { continue };
                        if Some(id) == held {
                            continue;
                        }
                        if i > 0 {
                            let prev = ids[i - 1];
                            let quiet = |p: u64| p != self.active && self.tab_hover != Some(p) && held != Some(p);
                            if quiet(id) && quiet(prev) {
                                area = area.child(div().absolute().left(px(tx)).top(px(11.)).w(px(1.)).h(px(12.)).bg(line));
                            }
                        }
                        area = area.child(self.top_tab(id, tx, tw, paper, t, cx));
                    }
                    if let Some(id) = held {
                        if let Some(&(tx, tw)) = self.tab_anim.get(&id) {
                            area = area.child(self.top_tab(id, tx, tw, paper, t, cx));
                        }
                    }
                }
                mid.child(area)
            }
            Some(buf) => {
                let f = field_text_sel(&buf, "Pesquisar ou digitar endereço", true, 13.5, self.edit_fresh);
                let f = match self.url_ghost() {
                    Some(g) => div().flex().items_center().min_w_0().overflow_hidden().child(f).child(div().text_size(px(13.5)).whitespace_nowrap().text_color(theme::text_faint()).child(g)).into_any_element(),
                    None => f.into_any_element(),
                };
                mid.px(px(10.)).gap(px(7.)).child(icon("search", 14., dim)).child(f)
            }
            None => mid
                .relative()
                .group("addr-one")
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.start_addr_edit(cx);
                    cx.stop_propagation();
                }))
                // One tab: hovering shows its ×, like a browser's.
                .when(cur.is_some(), |d| {
                    let sid = page.unwrap_or(self.active);
                    let x_ink = if paper { gpui::hsla(0., 0., 0., 0.55) } else { gpui::hsla(0., 0., 1., 0.6) };
                    d.child(
                        div()
                            .id("addr-x")
                            .absolute()
                            .left(px(8.))
                            .top_0()
                            .bottom_0()
                            .my_auto()
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .opacity(0.)
                            .group_hover("addr-one", |st| st.opacity(1.))
                            .hover(move |st| st.bg(hover_bg))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close(sid, window, cx);
                            }))
                            .child(icon("x@b", 11., x_ink)),
                    )
                })
                .children(cur.map(|(g, t)| {
                    div().flex().items_center().gap(px(7.)).max_w(at.size.width - px(320.)).min_w(px(60.))
                        .child(div().flex_none().child(g))
                        .child(div().min_w_0().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(ink).whitespace_nowrap().overflow_hidden().text_ellipsis().child(t))
                })),
        };
        div()
            .id("addr")
            // Over the title bar: its double click (zoom the window) must not see clicks here.
            .occlude()
            .absolute()
            .left(at.origin.x)
            .top(at.origin.y)
            .w(at.size.width)
            .h(at.size.height)
            .px(px(3.))
            .flex()
            .items_center()
            .rounded(px(TAB_R))
            .when(theme::mode() == 3, |d| d.bg(gpui::hsla(0., 0., 0., 0.42)))
            .when(self.top_solid, |d| d.bg(if theme::paper() { gpui::hsla(0., 0., 0., 0.05) } else { gpui::hsla(0., 0., 1., 0.07) }))
            .border_1()
            .border_color(gpui::hsla(0., 0., 1., 0.14))
            // Just the tabs (or the field): the workspace has its own pill on the left, like Safari.
            .child(mid)
            // A page in front: Safari's reload sits at the field's right end.
            .when(self.addr_web().is_some() && !self.editing.as_ref().is_some_and(|e| e.0 == ADDR_EDIT), |d| {
                d.child(
                    div()
                        .id("addr-reload")
                        .flex_none()
                        .size(px(30.))
                        .mr(px(3.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .group("lit-addr-reload")
                        .active(|s| s.opacity(0.7))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| this.run(Action::WebNav(0), window, cx)))
                        .child(lit_icon("addr-reload", "refresh@b", 15., theme::text_dim(), true)),
                )
            })
    }

    /// The tabs under the toolbar, Safari style: they share the whole width (drag one sideways
    /// to move it, down to tear it off), the channels at the end.
    fn render_tabbar(&self, vp: gpui::Size<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let paper = theme::paper();
        let (ink, dim, line, on_bg) = if paper {
            (gpui::hsla(0., 0., 0.08, 1.), gpui::hsla(0., 0., 0.36, 1.), gpui::hsla(0., 0., 0., 0.12), gpui::hsla(0., 0., 0., 0.07))
        } else {
            (theme::text(), theme::text_dim(), gpui::hsla(0., 0., 1., 0.10), gpui::hsla(0., 0., 1., 0.11))
        };
        let hover_bg = if paper { gpui::hsla(0., 0., 0., 0.05) } else { gpui::hsla(0., 0., 1., 0.06) };
        let t = self.started.elapsed().as_secs_f32();
        let wi = self.cur_ws();
        let cell = self.tab_area.clone();
        let mut area = div()
            .id("tab-area")
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .overflow_hidden()
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 {
                    this.run(Action::NewTerminal, window, cx);
                }
            }))
            .child(
                canvas(|_, _, _| {}, move |b, _, window, _| {
                    if cell.get() != b {
                        cell.set(b);
                        window.refresh();
                    }
                })
                .absolute()
                .size_full(),
            );
        if let Some(wi) = wi {
            let (ids, _, _) = self.tab_layout(wi);
            let held = match &self.drag {
                Some(Drag::Tab { id, moved: true, .. }) => Some(*id),
                _ => None,
            };
            for (i, &id) in ids.iter().enumerate() {
                let Some(&(tx, tw)) = self.tab_anim.get(&id) else { continue };
                if Some(id) == held {
                    continue;
                }
                // A hairline between two quiet tabs; none beside the one you're on or the hovered one.
                if i > 0 {
                    let prev = ids[i - 1];
                    let quiet = |p: u64| p != self.active && self.tab_hover != Some(p) && held != Some(p);
                    if quiet(id) && quiet(prev) {
                        area = area.child(div().absolute().left(px(tx)).top(px(8.)).w(px(1.)).h(px(14.)).bg(line));
                    }
                }
                area = area.child(self.top_tab(id, tx, tw, paper, t, cx));
            }
            if let Some(id) = held {
                if let Some(&(tx, tw)) = self.tab_anim.get(&id) {
                    area = area.child(self.top_tab(id, tx, tw, paper, t, cx));
                }
            }
        }
        let groups: Vec<String> = self.team.lock().map(|r| r.groups.iter().map(|g| g.name.clone()).collect()).unwrap_or_default();
        let mut chans = div().flex().flex_none().items_center().gap(px(2.));
        for (gi, g) in groups.iter().enumerate() {
            let on = self.menu == Menu::Channel && self.chan == *g;
            chans = chans.child(
                div()
                    .id(("tab-chan", gi))
                    .h(px(28.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(on_bg))
                    .hover(move |s| s.bg(hover_bg))
                    .text_size(px(12.4))
                    .text_color(if on { ink } else { dim })
                    .on_click(cx.listener(move |this, _, window, cx| this.run(Action::ChanOpen(gi), window, cx)))
                    .child(div().text_color(theme::text_faint()).child("#"))
                    .child(SharedString::from(g.clone())),
            );
        }
        div()
            .id("tabbar")
            .absolute()
            .left(px(12.))
            .top(px(TITLEBAR_H + 1.))
            .w(vp.width - px(24.))
            .h(px(TABROW_H - 4.))
            .flex()
            .items_center()
            .gap(px(4.))
            // Closing tabs keeps their width until the mouse leaves, so the next X is under it.
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if !*h && this.tab_freeze.take().is_some() {
                    cx.notify();
                }
            }))
            .child(area)
            .when(!groups.is_empty(), |d| d.child(div().w(px(1.)).h(px(16.)).flex_none().bg(line)).child(chans))
    }

    /// One tab on top, at `x` in the strip, `w` wide: icon and name in the middle, the X on the
    /// left when the mouse is over it. Press to pick it and start dragging it.
    fn top_tab(&self, id: u64, x: f32, w: f32, paper: bool, t: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(s) = self.session(id) else { return div().into_any_element() };
        let on = id == self.active;
        let held = matches!(&self.drag, Some(Drag::Tab { id: h, moved: true, .. }) if *h == id);
        let mini = self.session(id).and_then(|s| self.ws_idx(s.ws)).is_some_and(|wi| self.workspaces[wi].floats.iter().any(|f| f.id == id && f.minimized));
        let afloat = !mini && self.session(id).and_then(|s| self.ws_idx(s.ws)).is_some_and(|wi| self.workspaces[wi].floats.iter().any(|f| f.id == id));
        let (ic, col) = s.icon();
        let (ink, dim) = if paper { (gpui::hsla(0., 0., 0.08, 1.), gpui::hsla(0., 0., 0.40, 1.)) } else { (theme::text(), theme::text_dim()) };
        // Safari 26: the tab you're on is a soft, slightly lighter lozenge (no outline) whose
        // corners follow the field's; others are bare text, and hovering one barely lights it.
        let active_bg = if paper { gpui::hsla(0., 0., 1., 0.95) } else { gpui::hsla(0., 0., 1., 0.17) };
        let hover_bg = if paper { gpui::hsla(0., 0., 0., 0.035) } else { gpui::hsla(0., 0., 1., 0.045) };
        let g: SharedString = format!("tab-{id}").into();
        let x_ink = if paper { gpui::hsla(0., 0., 0., 0.55) } else { gpui::hsla(0., 0., 1., 0.6) };
        let close = div()
            .id(("tab-x", id as usize))
            .absolute()
            .left(px(8.))
            .top(px(8.))
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .opacity(0.)
            .group_hover(g.clone(), |st| st.opacity(1.))
            .hover(move |st| st.bg(if paper { gpui::hsla(0., 0., 0., 0.10) } else { gpui::hsla(0., 0., 1., 0.14) }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.tab_freeze = Some(this.tab_anim.get(&id).map(|a| a.1).unwrap_or(w));
                this.close(id, window, cx);
            }))
            .child(icon("x@b", 11., x_ink));
        div()
            .id(("tab", id as usize))
            .group(g.clone())
            .absolute()
            .left(px(x + 1.))
            .top(px(0.))
            .w(px((w - 2.0).max(0.0)))
            .h(px(TAB_IN_H))
            .px(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .rounded(px(TAB_IN_H / 2.0))
            .overflow_hidden()
            .cursor_pointer()
            .when(on || held, |d| d.bg(active_bg).shadow(vec![gpui::BoxShadow { color: gpui::hsla(0., 0., 0., if paper { 0.10 } else { 0.28 }), offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) }]))
            .when(!on && !held, |d| d.hover(move |st| st.bg(hover_bg)))
            // A minimized pane waits here dimmed; a click puts it back where it was.
            .when(mini && !on, |d| d.opacity(0.45))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                let was = this.tab_hover;
                if *h {
                    this.tab_hover = Some(id);
                } else if this.tab_hover == Some(id) {
                    this.tab_hover = None;
                }
                if was != this.tab_hover {
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.tab_press_edit = !mini && this.active == id;
                if mini { this.restore(id, window, cx) } else { this.select(id, window, cx) }
                let tx = this.tab_anim.get(&id).map(|a| a.0).unwrap_or(0.0);
                let grab = ev.position.x - this.tab_area.get().origin.x - px(tx);
                this.drag = Some(Drag::Tab { id, start: ev.position, grab, at: ev.position, moved: false });
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.tab_freeze = Some(this.tab_anim.get(&id).map(|a| a.1).unwrap_or(w));
                this.close(id, window, cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.open_session_menu(id, ev.position, cx);
                cx.stop_propagation();
            }))
            .child(close)
            .child(div().flex_none().child(if s.agent.is_none() && ic == "terminal" { duo(ic, 15., col).into_any_element() } else { icon(ic, 15., col).into_any_element() }))
            .child(
                div().min_w_0().text_size(px(13.)).whitespace_nowrap().overflow_hidden().text_ellipsis()
                    .text_color(if on { ink } else { dim })
                    .font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                    .child(match &s.kind {
                        // The page you're on shows its address in the field, like Safari.
                        Kind::Web(w) if on => {
                            let u = w.url();
                            let host = u.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").split('/').next().unwrap_or("").to_string();
                            if u.starts_with("about:") || host.is_empty() { s.title(cx) } else { host.into() }
                        }
                        _ => s.title(cx),
                    }),
            )
            // Floating over the others: the tab says so with the picture-in-picture mark.
            .when(afloat, |d| d.child(div().flex_none().child(icon("pip@b", 13., if on { ink } else { dim }))))
            .children(status_mark(s, t))
            .into_any_element()
    }

    fn render_splash(&self, since: f32) -> impl IntoElement {
        let sig = self.signature.clone();
        let draw = ease_in_out(since / SPLASH_DRAW);
        let sheen = ((since - SPLASH_DRAW) / (SPLASH_HOLD - SPLASH_DRAW)).clamp(0.0, 1.0);
        let fade = ((since - SPLASH_HOLD) / (SPLASH_END - SPLASH_HOLD)).clamp(0.0, 1.0);
        let light = 1.0 - 0.28 * (sheen * std::f32::consts::PI).sin();
        let alpha = 1.0 - ease_in_out(fade);
        div()
            .id("splash")
            .absolute()
            .size_full()
            .bg(gpui::black().opacity(1.0 - ease_in_out(((since - SPLASH_HOLD - 0.15) / 0.55).clamp(0.0, 1.0))))
            .occlude()
            .child(
                canvas(|_, _, _| {}, move |b, _, window, _| {
                    let w = (f32::from(b.size.width) * 0.36).min(420.0);
                    let h = w / 3.2;
                    let lift = 6.0 * ease_in_out(fade);
                    let r = Bounds::new(
                        point(b.origin.x + (b.size.width - px(w)) / 2.0, b.origin.y + (b.size.height - px(h)) / 2.0 - px(lift + 10.0)),
                        gpui::size(px(w), px(h)),
                    );
                    sig.paint(r, draw, px((w / 70.0).max(3.0)), gpui::hsla(0.0, 0.0, light, alpha), window);
                })
                .size_full(),
            )
    }

    /// "Ouvindo 0:04" / "Transcrevendo…" / an error, bottom-left, beside the dock.
    fn render_voice_status(&self, x: Pixels, vp: gpui::Size<Pixels>) -> Option<gpui::AnyElement> {
        let t = self.started.elapsed().as_secs_f32();
        let (dot, text): (Hsla, String) = match (&self.voice.state, &self.voice.error) {
            (voice::State::Recording { since, .. }, _) if self.voice.busy > 0 => {
                let s = since.elapsed().as_secs();
                (theme::rec(), format!("Ouvindo  {}:{:02}   ·   transcrevendo {} em segundo plano", s / 60, s % 60, self.voice.busy))
            }
            (voice::State::Recording { since, .. }, _) => {
                let s = since.elapsed().as_secs();
                (theme::rec(), format!("Ouvindo  {}:{:02}   ·   clique no microfone ou {} pra enviar, Esc cancela", s / 60, s % 60, voice_keys()))
            }
            (_, Some((e, _))) => (theme::attention(), e.clone()),
            _ if self.voice.busy > 1 => (theme::accent(), format!("Transcrevendo {}…", self.voice.busy)),
            _ if self.voice.busy == 1 => (theme::accent(), "Transcrevendo…".to_string()),
            _ => return None,
        };
        let pulse = 0.55 + 0.45 * (t * 5.0).sin().abs();
        Some(
            div()
                .absolute()
                .left(x)
                .bottom(px(12.))
                .h(px(DOCK_H))
                .flex()
                .items_center()
                .child(
                    div()
                        .h(px(30.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded_full()
                        .bg(gpui::hsla(0., 0., 1., 0.06))
                        .border_1()
                        .border_color(theme::hairline())
                        .child(div().size(px(8.)).rounded_full().bg(dot.opacity(pulse)))
                        .child(div().text_size(px(12.5)).text_color(theme::text_soft()).whitespace_nowrap().child(SharedString::from(text))),
                )
                .max_w(vp.width - x - px(dock_w(self.chips.len(), &self.config) + 30.))
                .overflow_hidden()
                .into_any_element(),
        )
    }

    /// A picture blown up over the content area.
    /// "Send to…" buttons for a picture you're looking at: your phone, WhatsApp favorites.
    fn send_chips(&self, p: &Path, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut v = vec![];
        let mut targets: Vec<(Target, String, &'static str)> = vec![];
        if self.remote.is_some() {
            targets.push((Target::Phone, "iPhone".into(), "phone"));
        }
        if self.wa_paired {
            for (i, f) in self.config.favorites.iter().enumerate().take(4) {
                targets.push((Target::Chat(i), first_name(&f.1).to_string(), "message"));
            }
        }
        let done = self.throw_sent.as_ref().filter(|s| s.1.elapsed() < Duration::from_millis(2500)).map(|s| (s.0, s.2.clone()));
        for (k, (tg, label, ic)) in targets.into_iter().enumerate() {
            let path = p.to_path_buf();
            let state = done.as_ref().filter(|d| d.0 == tg).map(|d| d.1.clone());
            let (ic, label) = match &state {
                Some(Some(Ok(()))) => ("check", "Sent".to_string()),
                Some(None) => (ic, "Sending…".to_string()),
                Some(Some(Err(_))) => ("x", "Failed".to_string()),
                None => (ic, label),
            };
            v.push(
                div()
                    .id(("pv-send", k))
                    .h(px(26.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(gpui::hsla(0., 0., 1., 0.07))
                    .border_1()
                    .border_color(theme::hairline())
                    .cursor_pointer()
                    .hover(|s| s.bg(gpui::hsla(0., 0., 1., 0.13)))
                    .text_size(px(12.))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.throw_to(tg, vec![path.clone()], cx);
                    }))
                    .child(icon(ic, ICON_SM, if tg == Target::Phone { theme::text() } else { theme::green() }))
                    .child(SharedString::from(label))
                    .into_any_element(),
            );
        }
        v
    }

    fn render_preview(&self, p: PathBuf, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.content;
        let name: SharedString = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into();
        let open_p = p.clone();
        div()
            .id("preview")
            .absolute()
            .left(c.origin.x)
            .top(c.origin.y)
            .w(c.size.width)
            .h(c.size.height)
            .occlude()
            .rounded(px(14.))
            .bg(gpui::hsla(0., 0., 0.03, 1.))
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.preview = None;
                cx.notify();
            }))
            .child(
                div()
                    .h(px(40.))
                    .flex_none()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("image", ICON, theme::text_dim()))
                    .child(div().flex_1().min_w_0().text_size(px(12.8)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(name))
                    .children(self.send_chips(&p, cx))
                    .child(
                        head_button(("pv-open", 0), "external", theme::icon()).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            let _ = std::process::Command::new("open").arg(&open_p).spawn();
                            cx.stop_propagation();
                        }),
                    )
                    .child(head_button(("pv-x", 0), "x", theme::icon())),
            )
            .child(
                div().flex_1().min_h_0().mx(px(16.)).mb(px(16.)).relative().overflow_hidden().child(
                    gpui::img(p).absolute().top_0().left_0().w_full().h_full().object_fit(ObjectFit::Contain),
                ),
            )
    }

    /// Thumbnails under a terminal: click to see big, × to drop it from the strip.
    fn render_strip(&self, id: u64, shots: &[PathBuf], fresh: Option<&PathBuf>, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut row = div().flex().items_center().gap(px(8.));
        if let Some(p) = fresh {
            row = row.child(
                div()
                    .id(("shot-fresh", id as usize))
                    .group("fresh")
                    .relative()
                    .flex_none()
                    .size(px(52.))
                    .rounded(px(9.))
                    .overflow_hidden()
                    .border_2()
                    .border_color(theme::blue())
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.use_fresh_shot(id, cx)))
                    .child(gpui::img(p.clone()).absolute().top_0().left_0().w_full().h_full().object_fit(ObjectFit::Cover))
                    // Dark veil with a plus: "this one is new, tap to add".
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui::hsla(0., 0., 0., 0.45))
                            .group_hover("fresh", |s| s.bg(gpui::hsla(0., 0., 0., 0.2)))
                            .child(icon("plus", ICON, theme::text())),
                    )
                    .child(
                        div()
                            .id(("fresh-x", id as usize))
                            .absolute()
                            .top(px(3.))
                            .right(px(3.))
                            .size(px(16.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui::hsla(0., 0., 0., 0.75))
                            .opacity(0.0)
                            .group_hover("fresh", |s| s.opacity(1.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.fresh_shot = None;
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(icon("x", ICON_SM, theme::text())),
                    ),
            );
        }
        for (i, p) in shots.iter().enumerate().rev() {
            let g: SharedString = format!("shot-{id}-{i}").into();
            let (open, gone) = (p.clone(), p.clone());
            row = row.child(
                div()
                    .id(gpui::ElementId::Name(g.clone()))
                    .group(g.clone())
                    .relative()
                    .flex_none()
                    .size(px(52.))
                    .rounded(px(9.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(theme::hairline())
                    .bg(gpui::hsla(0., 0., 1., 0.04))
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme::drop_border()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.preview = Some(open.clone());
                        cx.notify();
                    }))
                    .child(gpui::img(p.clone()).absolute().top_0().left_0().w_full().h_full().object_fit(ObjectFit::Cover))
                    .child(
                        div()
                            .id(("shot-x", i))
                            .absolute()
                            .top(px(3.))
                            .right(px(3.))
                            .size(px(16.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui::hsla(0., 0., 0., 0.75))
                            .opacity(0.0)
                            .group_hover(g, |s| s.opacity(1.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(i) = this.idx(id) {
                                    let s = &mut this.sessions[i];
                                    s.shots.retain(|x| *x != gone);
                                    s.dismissed.push(gone.clone());
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(icon("x", ICON_SM, theme::text())),
                    ),
            );
        }
        row = row.child(
            div()
                .id(("shot-add", id as usize))
                .flex_none()
                .size(px(52.))
                .rounded(px(9.))
                .border_1()
                .border_dashed()
                .border_color(theme::hairline())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover_row()))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_files(id, window, cx)))
                .child(icon("plus", ICON, theme::text_faint())),
        );
        div()
            .id(("strip", id as usize))
            .h(px(STRIP_H))
            .flex_none()
            .pt(px(8.))
            .pb(px(8.))
            .border_t_1()
            .border_color(theme::seam())
            .overflow_x_scroll()
            .child(row)
            .into_any_element()
    }

    fn render_divider(&self, i: usize, d: &Divider, cx: &mut Context<Self>) -> impl IntoElement {
        let h = fat_hit(d);
        let ws = self.cur_ws().map(|w| self.workspaces[w].id).unwrap_or(0);
        let (path, dir, area) = (d.path.clone(), d.dir, d.area);
        let active = matches!(&self.drag, Some(Drag::Divider { path: p, .. }) if *p == d.path);
        // A small thick grip (a rounded pill in the middle of the seam), not a full-length hairline.
        let (rest, lit) = if theme::paper() { (gpui::hsla(0., 0., 0., 0.22), gpui::hsla(0., 0., 0., 0.45)) } else { (gpui::hsla(0., 0., 1., 0.24), gpui::hsla(0., 0., 1., 0.55)) };
        let line = div().flex_none().rounded_full().bg(if active { theme::drop_border() } else { rest }).group_hover("seam", move |s| s.bg(lit));
        let line = match dir {
            Dir::Row => line.w(px(4.)).h(px(36.)),
            Dir::Col => line.h(px(4.)).w(px(36.)),
        };
        let el = div()
            .id(("divider", i))
            .group("seam")
            .absolute()
            .left(h.origin.x)
            .top(h.origin.y)
            .w(h.size.width)
            .h(h.size.height)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                this.drag = Some(Drag::Divider { ws, path: path.clone(), dir, area });
                cx.stop_propagation();
                cx.notify();
            }))
            .child(line);
        match dir {
            Dir::Row => el.cursor_col_resize(),
            Dir::Col => el.cursor_row_resize(),
        }
    }

    /// One pane: a header (drag handle, name, buttons) over its terminal or page.
    fn render_pane(&self, id: u64, b: Bounds<Pixels>, floating: bool, multi: bool, _copied: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(s) = self.session(id) else { return div().into_any_element() };
        let active = id == self.active;
        let (ic, col) = s.icon();
        let title = s.title(cx);
        let n = id as usize;
        let group: SharedString = format!("pane-{id}").into();
        let zoomed = self.cur_ws().is_some_and(|w| self.workspaces[w].zoom == Some(id));
        let on_board = floating && self.board_on();
        let is_web = matches!(s.kind, Kind::Web(_));

        // Name (or URL) — double-click to rename, drag to float / move.
        let editing = self.editing.as_ref().filter(|e| e.0 == id);
        let name_el = match editing {
            Some((_, buf, kind)) => {
                let f = field_text_sel(buf, if *kind == EditKind::Url { "Search or type a URL" } else { "Name" }, true, 12.8, self.edit_fresh);
                match self.url_ghost() {
                    // The suggestion, faint after the caret (Tab, → or Enter takes it).
                    Some(g) => div().flex().items_center().min_w_0().overflow_hidden().child(f).child(div().text_size(px(12.8)).whitespace_nowrap().text_color(theme::text_faint()).child(g)).into_any_element(),
                    None => f.into_any_element(),
                }
            }
            // Tabs on top, the address lives in the toolbar: the page here is just its title and
            // domain (a click hands the typing to the toolbar's field).
            None if is_web && self.config.tabs_top => div().flex_1().into_any_element(),
            // A browser shows its address, like Safari: one click and you type a new one.
            None if is_web => {
                let url = match &s.kind { Kind::Web(w) => w.url(), _ => String::new() };
                let url = if url.starts_with("about:") { String::new() } else { url };
                let bare = url.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").trim_end_matches('/');
                let (host, rest) = match bare.find('/') { Some(i) => (&bare[..i], &bare[i..]), None => (bare, "") };
                let shown: SharedString = if host.is_empty() { "Search or type a URL".into() } else { host.to_string().into() };
                div()
                    .id(("url", n))
                    .flex_1()
                    .min_w_0()
                    .h(px(22.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_text()
                    .hover(|s| s.bg(theme::hover_row()))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_size(px(12.8))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.select(id, window, cx);
                        this.start_edit(id, EditKind::Url, cx);
                        cx.stop_propagation();
                    }))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(if active || !multi { theme::text() } else { theme::text_dim() }).child(shown))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(theme::text_faint()).child(SharedString::from(rest.to_string())))
                    .into_any_element()
            }
            None => div()
                .text_size(px(12.8))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if active || !multi { theme::text() } else { theme::text_dim() })
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(title)
                .into_any_element(),
        };
        let handle = div()
            .id(("handle", n))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_grab()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                if ev.click_count >= 2 {
                    let web = this.session(id).is_some_and(|s| matches!(s.kind, Kind::Web(_)));
                    this.select(id, window, cx);
                    if web && this.config.tabs_top {
                        // The address is typed up in the toolbar.
                        this.start_addr_edit(cx);
                    } else {
                        let kind = if web { EditKind::Url } else { EditKind::Name };
                        this.start_edit(id, kind, cx);
                    }
                } else {
                    this.select(id, window, cx);
                    this.start_pane_drag(id, ev.position);
                }
                cx.stop_propagation();
            }))
            // A plain shell is just its name (like Govi); agents and browsers keep their mark.
            .children((s.agent.is_some() || is_web && !self.config.tabs_top).then(|| icon(ic, ICON, col)))
            .child(name_el)
            .when(!(is_web && self.config.tabs_top), |d| d.child(
                div()
                    .id(("rename", n))
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(|s| s.bg(theme::hover_row()))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.select(id, window, cx);
                        this.start_edit(id, EditKind::Name, cx);
                        cx.stop_propagation();
                    }))
                    .child(icon("chevron-down", ICON_SM, theme::text_faint())),
            ));

        // Small panes keep only the buttons that matter.
        let w = f32::from(b.size.width);
        let tiny = w < 300.0;
        let mut buttons = div().flex().flex_none().items_center().gap(px(1.));
        let lg: SharedString = format!("lights-{n}").into();
        let mut lights = div().id(("lights", n)).group(lg.clone()).flex().flex_none().items_center().gap(px(8.)).px(px(6.));
        if !is_web && !tiny {
            let n_shots = s.shots.len();
            buttons = buttons
                .child(head_button(("p-web", n), "globe", theme::icon()).on_click(cx.listener(move |this, _, window, cx| this.web_beside(id, window, cx))))
                .child(head_button(("p-img", n), "image", theme::icon()).on_click(cx.listener(move |this, _, window, cx| this.pick_files(id, window, cx))));
            if n_shots > 0 {
                let shown = s.strip;
                buttons = buttons.child(
                    head_button(("p-eye", n), if shown { "eye" } else { "eye-off" }, if shown { theme::blue() } else { theme::icon() }).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.idx(id) {
                            this.sessions[i].strip = !this.sessions[i].strip;
                        }
                        cx.notify();
                    })),
                );
            }
        }
        if is_web && self.config.tabs_top {
            // Minimal: the toolbar has back/forward/reload, the page keeps only browser mode.
            buttons = buttons.when(!floating && !self.browsing(id), |d| {
                d.child(head_button(("w-mode", n), "pip", theme::icon()).on_click(cx.listener(move |this, _, window, cx| this.toggle_browse(id, window, cx))))
            });
        } else if is_web {
            // Back and forward, dimmed when there's nowhere to go.
            let (can_back, can_fwd) = match &s.kind { Kind::Web(w) => (w.can_back(), w.can_forward()), _ => (false, false) };
            buttons = buttons
                .child(head_button(("w-back", n), "arrow-left", if can_back { theme::icon() } else { theme::text_faint() }).on_click(cx.listener(move |this, _, _, _| {
                    if let Some(Session { kind: Kind::Web(w), .. }) = this.session(id) {
                        w.back();
                    }
                })))
                .child(head_button(("w-fwd", n), "arrow-right", if can_fwd { theme::icon() } else { theme::text_faint() }).on_click(cx.listener(move |this, _, _, _| {
                    if let Some(Session { kind: Kind::Web(w), .. }) = this.session(id) {
                        w.forward();
                    }
                })))
                .child(head_button(("w-reload", n), "refresh", theme::icon()).on_click(cx.listener(move |this, _, _, _| {
                    if let Some(Session { kind: Kind::Web(w), .. }) = this.session(id) {
                        w.reload();
                    }
                })))
                .when(!floating && !self.browsing(id), |d| {
                    let on = self.browsing(id);
                    d.child(head_button(("w-mode", n), "pip", if on { theme::accent() } else { theme::icon() }).on_click(cx.listener(move |this, _, window, cx| this.toggle_browse(id, window, cx))))
                });
        }
        if is_web && self.browsing(id) {
        } else if floating && on_board {
            // A card on the canvas: its role, then close (the menu has the rest).
            buttons = buttons
                .child(head_button(("f-role", n), "tag", if s.role.is_some() { theme::accent() } else { theme::icon() }).on_click(cx.listener(move |this, _, _, cx| this.start_edit(id, EditKind::Role, cx))))
                ;
            lights = lights.child(light(("f-x", n), "x", RED, &lg).on_click(cx.listener(move |this, _, window, cx| this.close(id, window, cx))));
        } else if floating {
            lights = lights
                .child(light(("f-x", n), "x", RED, &lg).on_click(cx.listener(move |this, _, window, cx| this.close(id, window, cx))))
                .child(light(("f-min", n), "minus", YELLOW, &lg).on_click(cx.listener(move |this, _, window, cx| this.minimize(id, window, cx))))
                .child(light(("f-dock", n), "square", GREEN, &lg).on_click(cx.listener(move |this, _, window, cx| this.dock_back(id, window, cx))));
        } else {
            // Split, new and copy stay on ⌘D / ⌘T / the menu: the header keeps only close, min, max,
            // as the Mac's own three lights.
            lights = lights
                .child(light(("p-x", n), "x", RED, &lg).on_click(cx.listener(move |this, _, window, cx| this.close(id, window, cx))))
                .child(light(("p-min", n), "minus", YELLOW, &lg).on_click(cx.listener(move |this, _, window, cx| this.minimize(id, window, cx))))
                .child(light(("p-max", n), if zoomed { "minimize" } else { "maximize" }, GREEN, &lg).on_click(cx.listener(move |this, _, _, cx| this.toggle_zoom(id, cx))));
        }
        let pill_mode = self.web_pill(id);
        let any_btn = is_web || !tiny || (floating && on_board);
        // Buttons stay quiet until you're on the pane.
        // They float over the right end of the header, so a quiet pane's name gets the full width.
        // Opaque to clicks too: a button press mustn't also land on the address bar under it.
        let card_bg = if theme::mode() == 2 { gpui::white() } else { gpui::hsla(0., 0., 0.04, 1.) };
        let capsule = if theme::mode() == 2 { (gpui::hsla(0., 0., 0., 0.04), gpui::hsla(0., 0., 0., 0.08)) } else { (gpui::hsla(0., 0., 1., 0.05), gpui::hsla(0., 0., 1., 0.08)) };
        let buttons = div().flex().items_center().gap(px(6.)).when(any_btn, |d| d.child(div().h(px(30.)).px(px(2.)).flex().items_center().rounded_full().bg(capsule.0).border_1().border_color(capsule.1).child(buttons))).child(lights);
        let buttons = div().id(("p-btns", n)).occlude().absolute().top_0().right(px(if floating { 6. } else { 2. })).h_full().pl(px(12.)).flex().items_center().bg(if floating { card_bg } else { theme::canvas_fill() }).child(buttons);
        // In browser mode the page's buttons stay out (the way back is always in sight).
        // The capsule occludes, so under the mouse the pane's group no longer counts as hovered:
        // its own hover keeps it lit (else the buttons vanish right when you reach for them).
        let buttons = if active || floating || (is_web && self.browsing(id)) { buttons } else { buttons.opacity(0.0).group_hover(group.clone(), |s| s.opacity(1.0)).hover(|s| s.opacity(1.0)) };
        let header = div().relative().h(px(HEAD_H)).flex_none().pl(px(if floating { 10. } else { 2. })).pr(px(if floating { 6. } else { 0. })).flex().items_center().overflow_hidden().child(handle).child(buttons);

        let body: gpui::AnyElement = match &s.kind {
            Kind::Term(v) => {
                let fresh = self.fresh_shot.as_ref().map(|f| &f.0).filter(|p| id == self.active && !s.shots.contains(p));
                let strip = ((s.strip && !s.shots.is_empty()) || fresh.is_some()).then(|| self.render_strip(id, if s.strip { &s.shots } else { &[] }, fresh, cx));
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .pl(px(if floating { 10. } else { 2. }))
                    .pr(px(if floating { 6. } else { 0. }))
                    .pt(px(4.))
                    .pb(px(if floating { 8. } else { 0. }))
                    .child(div().flex_1().min_h_0().overflow_hidden().child(gpui::AnyView::from(v.clone()).cached(gpui::StyleRefinement::default().size_full())))
                    .children(strip)
                    .into_any_element()
            }
            Kind::Web(_) => div().flex_1().into_any_element(),
        };

        let mut el = div()
            .id(("pane", n))
            .group(group)
            .absolute()
            .left(b.origin.x)
            .top(b.origin.y)
            .w(b.size.width)
            .h(b.size.height)
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if this.active != id {
                    this.select(id, window, cx);
                } else if !is_web {
                    // Clicks inside a page never reach us, so this pane may still look active
                    // while the page holds the keyboard: take it back.
                    this.release_web_keys();
                    if let Some(v) = this.session(id).and_then(|s| s.term()) {
                        v.read(cx).focus(window);
                    }
                }
            }))
            .when(!is_web, |d| {
                d.drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::drop_fill()).rounded(px(12.)))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| this.attach(id, paths.paths().to_vec(), window, cx)))
            })
            .when(!self.web_bare(id) && !pill_mode, |d| d.child(header))
            .children(on_board.then(|| {
                // What this one is for: always in sight on the canvas (click to write it).
                let editing_role = self.editing.as_ref().filter(|e| e.0 == id && e.2 == EditKind::Role).map(|e| e.1.clone());
                let role = s.role.clone();
                div()
                    .id(("p-role", n))
                    .mx(px(10.))
                    .mb(px(2.))
                    .h(px(24.))
                    .px(px(8.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(7.))
                    .cursor_text()
                    .bg(if role.is_some() || editing_role.is_some() { gpui::hsla(24. / 360., 0.7, 0.55, 0.12) } else { theme::wash(0.03) })
                    .hover(|s| s.bg(theme::wash(0.07)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.start_edit(id, EditKind::Role, cx);
                    }))
                    .child(icon("tag", 12., if role.is_some() { theme::accent() } else { theme::text_faint() }))
                    .child(match editing_role {
                        Some(buf) => field_text_sel(&buf, "o que esse terminal faz? (Enter salva e avisa o agente)", true, 12., false).flex_1().into_any_element(),
                        None => div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(if role.is_some() { theme::text_soft() } else { theme::text_faint() })
                            .child(role.unwrap_or_else(|| "Escreva o papel deste terminal…".into()))
                            .into_any_element(),
                    })
            }))
            .child(body);
        if floating {
            el = el
                .occlude()
                .rounded(px(12.))
                .bg(if theme::mode() == 2 { gpui::white() } else { gpui::hsla(0., 0., 0.04, 0.96) })
                .border_1()
                .border_color(if active { theme::float_border() } else { theme::float_border().opacity(0.55) })
                .shadow_lg()
                // Any edge or corner resizes it, like a Mac window (the strips reach a little outside).
                .child(self.resize_grip(("edge-l", n), id, (-1, 0), cx).top(px(14.)).bottom(px(14.)).left(px(-5.)).w(px(9.)).cursor_ew_resize())
                .child(self.resize_grip(("edge-r", n), id, (1, 0), cx).top(px(14.)).bottom(px(14.)).right(px(-5.)).w(px(9.)).cursor_ew_resize())
                .child(self.resize_grip(("edge-t", n), id, (0, -1), cx).left(px(14.)).right(px(14.)).top(px(-5.)).h(px(8.)).cursor_ns_resize())
                .child(self.resize_grip(("edge-b", n), id, (0, 1), cx).left(px(14.)).right(px(14.)).bottom(px(-5.)).h(px(9.)).cursor_ns_resize())
                .child(self.resize_grip(("corner-tl", n), id, (-1, -1), cx).left(px(-5.)).top(px(-5.)).size(px(18.)).cursor_nwse_resize())
                .child(self.resize_grip(("corner-tr", n), id, (1, -1), cx).right(px(-5.)).top(px(-5.)).size(px(18.)).cursor_nesw_resize())
                .child(self.resize_grip(("corner-bl", n), id, (-1, 1), cx).left(px(-5.)).bottom(px(-5.)).size(px(18.)).cursor_nesw_resize())
                .child(self.resize_grip(("corner-br", n), id, (1, 1), cx).right(px(-5.)).bottom(px(-5.)).size(px(18.)).cursor_nwse_resize());
            if !on_board {
                // The grab handle (iPad style): a little bar on top that says "pick me up".
                let gg: SharedString = format!("grip-{id}").into();
                el = el.child(
                    div()
                        .id(("grip", n))
                        .group(gg.clone())
                        .absolute()
                        .top(px(0.))
                        .left(b.size.width / 2.0 - px(30.))
                        .w(px(60.))
                        .h(px(12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_grab()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            this.select(id, window, cx);
                            this.start_pane_drag(id, ev.position);
                            cx.stop_propagation();
                        }))
                        .child(
                            div().w(px(36.)).h(px(4.)).rounded_full()
                                .bg(if active { theme::wash(0.34) } else { theme::wash(0.18) })
                                .group_hover(gg, |s| s.bg(theme::wash(0.55))),
                        ),
                );
            }
        }
        if on_board {
            let pg: SharedString = format!("pane-{id}").into();
            el = el
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(wi) = this.cur_ws() {
                        this.workspaces[wi].board.menu = Some((ev.position, Some(id)));
                    }
                    cx.notify();
                }))
                // The port: pull a cable out of it and drop it on another card (or a channel).
                .child(
                    div()
                        .id(("p-port", n))
                        .absolute()
                        .right(px(-8.))
                        .top(b.size.height / 2.0 - px(8.))
                        .size(px(16.))
                        .rounded_full()
                        .cursor_crosshair()
                        .bg(theme::accent())
                        .border_2()
                        .border_color(gpui::black())
                        .opacity(0.35)
                        .group_hover(pg, |s| s.opacity(1.0))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.drag = Some(Drag::Cable { from: id, at: ev.position });
                            cx.notify();
                        })),
                );
        }
        el.into_any_element()
    }

    /// An invisible strip on a floating pane's edge that resizes it along `axes` (width, height).
    fn resize_grip(&self, gid: (&'static str, usize), id: u64, edges: (i8, i8), cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div().id(gid).absolute().occlude().on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
            let from = this.cur_ws().and_then(|w| this.workspaces[w].floats.iter().find(|f| f.id == id).map(|f| f.b));
            if let Some(from) = from {
                this.float_glide = None;
                this.drag = Some(Drag::Resize { id, start: ev.position, from, edges });
            }
            cx.stop_propagation();
        }))
    }

    /// The agents' groups as channels: "# site · 3 agents" and an unread count. A click opens
    /// the channel beside the sidebar, Slack style.
    fn render_channels(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col();
        let groups: Vec<(String, Vec<u64>, usize)> = self
            .team
            .lock()
            .map(|r| r.groups.iter().map(|g| {
                // The person at the keyboard reads as member 0.
                let seen = g.seen.iter().find(|s| s.0 == 0).map(|s| s.1).unwrap_or(0);
                (g.name.clone(), g.members.clone(), g.log.len().saturating_sub(seen))
            }).collect())
            .unwrap_or_default();
        if groups.is_empty() {
            return list.child(
                div().mx(px(8.)).px(px(8.)).h(px(30.)).flex().items_center().gap(px(12.))
                    .child(icon("hash", ICON, theme::text_faint()))
                    .child(div().text_size(px(12.2)).text_color(theme::text_faint()).child("Press + or ask an agent")),
            );
        }
        for (gi, (name, members, unread)) in groups.into_iter().enumerate() {
            let open = self.menu == Menu::Channel && self.chan == name;
            let alive: Vec<&Session> = members.iter().filter_map(|id| self.session(*id)).collect();
            let working = alive.iter().filter(|s| s.was_busy).count();
            let mut row = div()
                .id(("chan", gi))
                .mx(px(8.))
                .h(px(30.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.run(Action::ChanOpen(gi), window, cx)))
                .child(icon("hash", ICON, if unread > 0 || open { theme::text() } else { theme::text_dim() }))
                .child(
                    div().flex_1().min_w_0().text_size(px(12.6)).whitespace_nowrap().overflow_hidden().text_ellipsis()
                        .font_weight(if unread > 0 { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                        .text_color(if unread > 0 || open { theme::text() } else { theme::text_soft() })
                        .child(SharedString::from(name.clone())),
                )
                .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(
                    if working > 0 { format!("{working}/{} working", alive.len()) } else { format!("{} agent{}", alive.len(), if alive.len() == 1 { "" } else { "s" }) },
                )));
            if unread > 0 && !open {
                row = row.child(
                    div().min_w(px(17.)).h(px(17.)).px(px(5.)).rounded_full().bg(theme::accent()).flex().items_center().justify_center()
                        .text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(gpui::black())
                        .child(SharedString::from(unread.min(99).to_string())),
                );
            }
            row = if open { row.bg(theme::selected_row()).border_color(theme::selected_border()) } else { row.hover(|s| s.bg(theme::hover_row())).active(|s| s.bg(theme::press_row())) };
            list = list.child(row);
        }
        list
    }

    /// @handles that fit what's being typed after the last "@" (plus @all).
    fn chat_suggestions(&self) -> Vec<(String, u64)> {
        let Some(at) = self.chat_buf.rfind('@') else { return vec![] };
        let typed = &self.chat_buf[at + 1..];
        if typed.contains(char::is_whitespace) || (at > 0 && !self.chat_buf[..at].ends_with(char::is_whitespace)) {
            return vec![];
        }
        let typed = typed.to_lowercase();
        let Ok(r) = self.team.lock() else { return vec![] };
        let Some(g) = r.groups.iter().find(|g| g.name == self.chan) else { return vec![] };
        let mut hs = crate::team::handles(g, &r.panes);
        hs.push(("all".into(), 0));
        hs.into_iter().filter(|h| h.0.starts_with(&typed)).take(5).collect()
    }

    fn chat_send(&mut self) {
        let text = self.chat_buf.trim().to_string();
        if text.is_empty() && self.chat_files.is_empty() {
            return;
        }
        let files = std::mem::take(&mut self.chat_files);
        if crate::team::post(&self.team, &self.chan, "you", None, &text, self.chat_thread, files.clone()).is_ok() {
            self.chat_buf.clear();
            self.chat_emoji = false;
            self.chat_len.set(usize::MAX);
        } else {
            self.chat_files = files;
        }
    }

    fn chan_drag_step(&mut self, cx: &mut Context<Self>) {
        let Some((resize, start, from)) = self.chan_drag else { return };
        let now = mouse_on_screen();
        // Screen y grows upward; the window's grows downward.
        let (dx, dy) = ((now.0 - start.0) as f32, (start.1 - now.1) as f32);
        if !self.chan_dragged && dx.abs() + dy.abs() < 4.0 {
            return;
        }
        self.chan_dragged = true;
        let vp = self.viewport;
        let mut b = from;
        if resize {
            b.size = gpui::size(
                (from.size.width + px(dx)).clamp(px(320.), (vp.width - from.origin.x - px(8.)).max(px(320.))),
                (from.size.height + px(dy)).clamp(px(300.), (vp.height - from.origin.y - px(8.)).max(px(300.))),
            );
        } else {
            b.origin = point(
                (from.origin.x + px(dx)).clamp(px(0.), (vp.width - px(80.)).max(px(0.))),
                (from.origin.y + px(dy)).clamp(px(TITLEBAR_H), (vp.height - px(60.)).max(px(TITLEBAR_H))),
            );
        }
        self.chan_rect = Some(b);
        cx.notify();
    }

    fn toggle_mini(&mut self, main: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        if self.mini_on {
            crate::menubar::hide();
            self.mini_on = false;
            self.mini_shut = Instant::now();
            return;
        }
        if self.mini_shut.elapsed() < Duration::from_millis(350) {
            return;
        }
        // Show the channel you were on, or the one that talked last.
        let pick = self.team.lock().ok().and_then(|r| {
            if r.groups.iter().any(|g| g.name == self.chan) {
                return None;
            }
            r.groups.iter().max_by_key(|g| g.log.last().map(|m| m.at).unwrap_or(0)).map(|g| g.name.clone())
        });
        if let Some(n) = pick {
            self.chan = n;
            self.chat_thread = None;
        }
        self.chat_len.set(usize::MAX);
        self.mini_on = true;
        if self.mini.is_some() {
            crate::menubar::show();
            return cx.notify();
        }
        // Made after this update: the popup reads Velvet as soon as it draws.
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            let h = crate::menubar::open(me.clone(), main, cx);
            if let Some(v) = me.upgrade() {
                v.update(cx, |v, cx| {
                    v.mini = h;
                    cx.notify();
                });
            }
        });
    }

    pub(crate) fn chat_window_closed(&mut self, cx: &mut Context<Self>) {
        self.chat_win = None;
        cx.notify();
    }

    pub(crate) fn mini_closed(&mut self, cx: &mut Context<Self>) {
        self.mini_on = false;
        self.mini_shut = Instant::now();
        cx.notify();
    }

    /// Keys typed in the mini chat: the channel's own key handling, as if it were open here.
    pub(crate) fn mini_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>, own_window: bool) {
        let (menu, rect, focus) = (self.menu, self.chan_rect, self.chat_focus);
        self.menu = Menu::Channel;
        self.chan_rect = None;
        self.capture_key(e, window, cx);
        // Esc in the popup closes it; the popped-out window stays (it has its red button).
        let closed = self.menu == Menu::None && !own_window;
        self.menu = menu;
        self.chan_rect = rect;
        self.chat_focus = focus;
        if closed {
            crate::menubar::hide();
            self.mini_on = false;
            self.mini_shut = Instant::now();
        }
        cx.notify();
    }

    fn mark_channel_read(&self, name: &str) {
        if let Ok(mut r) = self.team.lock() {
            if let Some(g) = r.groups.iter_mut().find(|g| g.name == name) {
                let n = g.log.len();
                match g.seen.iter_mut().find(|s| s.0 == 0) {
                    Some(s) => s.1 = n,
                    None => g.seen.push((0, n)),
                }
            }
        }
    }

    fn render_sidebar(&self, b: Bounds<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let mut open_list = div().flex().flex_col();
        for (gi, w) in self.workspaces.iter().enumerate() {
            let collapsed = self.collapsed.contains(&w.id);
            let wid = w.id;
            let name = w.label.clone().unwrap_or_else(|| short(&w.path));
            open_list = open_list.child(
                div()
                    .id(("group", gi))
                    .mx(px(8.))
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover_row()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.collapsed.iter().position(|c| *c == wid) {
                            this.collapsed.remove(i);
                        } else {
                            this.collapsed.push(wid);
                        }
                        cx.notify();
                    }))
                    .child(icon(if collapsed { "chevron-right" } else { "chevron-down" }, ICON_SM, theme::text_dim()))
                    .child(duo("folder", ICON, theme::purple()))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(name)),
            );
            if collapsed {
                continue;
            }
            // Terminals splitting the screen right now: a rail on the left ties them together.
            let order = w.order();
            let split: Vec<u64> = if self.pane_rects.len() > 1 { order.iter().copied().filter(|i| self.pane_rects.iter().any(|p| p.0 == *i)).collect() } else { vec![] };
            let t = self.started.elapsed().as_secs_f32();
            // Two "zsh ~" in a row can't be told apart: twins get their pane number (the one `velvet who` uses).
            let titles: Vec<SharedString> = order.iter().filter_map(|&i| self.session(i).map(|s| s.title(cx))).collect();
            for id in order {
                let Some(s) = self.session(id) else { continue };
                let twin = { let me = s.title(cx); titles.iter().filter(|t| **t == me).count() > 1 };
                let selected = id == self.active;
                let (ic, col) = s.icon();
                let floating = w.floats.iter().find(|f| f.id == id);
                let on_screen = split.contains(&id);
                let editing = self.editing.as_ref().filter(|e| e.0 == id && e.2 == EditKind::Name);
                let label = match editing {
                    Some((_, buf, _)) => field_text_sel(buf, "Name", true, 12.6, self.edit_fresh).flex_1().into_any_element(),
                    None => div()
                        .flex_1()
                        .text_size(px(12.6))
                        .text_color(if selected { theme::text() } else if on_screen { theme::text_soft() } else { theme::text_dim() })
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(!twin, |d| d.child(s.title(cx)))
                        .when(twin, |d| d.flex().child(div().min_w_0().overflow_hidden().text_ellipsis().child(s.title(cx))).child(div().flex_none().pl(px(6.)).text_color(theme::text_faint()).child(format!("{id}"))))
                        .into_any_element(),
                };
                let mut row = div()
                    .id(("session", id as usize))
                    .relative()
                    .ml(px(24.))
                    .mr(px(8.))
                    .my(px(1.))
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    // Click selects · double-click (or right-click) opens the menu · drag onto a pane to split.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.drag = None;
                            this.open_session_menu(id, ev.position, cx);
                        } else {
                            this.prev_active = this.active;
                            this.drag = Some(Drag::Row { id, start: ev.position, moved: false });
                        }
                        cx.stop_propagation();
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.prev_active = this.active;
                        this.open_session_menu(id, ev.position, cx);
                        cx.stop_propagation();
                    }))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        if ev.click_count() == 1 {
                            this.select(id, window, cx);
                        }
                    }))
                    .child(if s.agent.is_none() && ic == "terminal" { duo(ic, ICON, col).into_any_element() } else { icon(ic, ICON, col).into_any_element() })
                    .child(label);
                if let Some(f) = floating {
                    row = row.child(icon(if f.minimized { "minus" } else { "move" }, ICON_SM, theme::text_faint()));
                }
                row = row.children(status_mark(s, t));
                let g: SharedString = format!("row-{id}").into();
                row = row.group(g.clone()).child(
                    div()
                        .id(("row-x", id as usize))
                        .size(px(18.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .opacity(0.)
                        .group_hover(g, |st| st.opacity(1.))
                        .hover(|st| st.bg(gpui::hsla(0., 0., 1., 0.12)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close(id, window, cx);
                        }))
                        .child(icon("x", ICON_SM, theme::text_dim())),
                );
                if on_screen {
                    let first = split.first() == Some(&id);
                    let last = split.last() == Some(&id);
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(-11.))
                            .top(px(if first { 6. } else { -2. }))
                            .bottom(px(if last { 6. } else { -2. }))
                            .w(px(2.))
                            .rounded_full()
                            .bg(if selected { theme::blue() } else { theme::blue().opacity(0.38) }),
                    );
                }
                row = if selected {
                    row.bg(theme::selected_row()).border_color(theme::selected_border())
                } else {
                    row.hover(|s| s.bg(theme::hover_row())).active(|s| s.bg(theme::press_row()))
                };
                open_list = open_list.child(row);
            }
        }

        let mut saved_list = div().flex().flex_col();
        for (i, p) in self.saved.iter().enumerate() {
            // Already open: it's up there in "Open projects", no need to list it twice.
            if self.workspaces.iter().any(|w| w.path == p.path) {
                continue;
            }
            saved_list = saved_list.child(
                div()
                    .id(("saved", i))
                    .mx(px(8.))
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover_row()))
                    .active(|s| s.bg(theme::press_row()))
                    .on_click(cx.listener(move |this, _, window, cx| this.run(Action::Project(i), window, cx)))
                    .child(duo("folder", ICON, gpui::rgba(theme::FOLDER_COLORS[i % 5]).into()))
                    .child(div().text_size(px(12.6)).text_color(theme::text_soft()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(p.name.clone())),
            );
        }

        let channel_list = self.render_channels(cx);

        div()
            .absolute()
            .left(b.origin.x)
            .top(b.origin.y)
            .w(b.size.width)
            .h(b.size.height)
            .rounded(px(SIDEBAR_R))
            .bg(theme::glass_tint())
            .border_1()
            .border_color(theme::glass_border())
            .overflow_hidden()
            .flex()
            .flex_col()
            // Light catching the top edge of the glass.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(SIDEBAR_R))
                    .right(px(SIDEBAR_R))
                    .h(px(1.))
                    .bg(gpui::linear_gradient(90., gpui::linear_color_stop(gpui::hsla(0.08, 0.5, 0.85, 0.05), 0.), gpui::linear_color_stop(gpui::hsla(0.08, 0.6, 0.9, 0.32), 0.35))),
            )
            .child(
                div()
                    .pl(px(16.))
                    .pr(px(8.))
                    .pt(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(14.2)).font_weight(FontWeight::BOLD).child("Workspaces"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(icon_button("sb-filter", "list-filter").on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Palette, cx))))
                            .child(icon_button("sb-folder", "folder-plus").on_click(cx.listener(|this, _, window, cx| this.run(Action::AddProject, window, cx))))
                            .child(icon_button("sb-new", "plus").on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                                this.toggle_menu(Menu::Plus, cx);
                                if this.menu == Menu::Plus {
                                    this.plus_at = Some(e.position());
                                }
                            }))),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(section("Open projects"))
                    .child(open_list)
                    .child(
                        div().flex().items_center().pr(px(8.))
                            .child(div().flex_1().child(section("Channels")))
                            .child(div().pt(px(11.)).child(icon_button("sb-chan-new", "plus").size(px(22.)).on_click(cx.listener(|this, _, window, cx| this.run(Action::ChanCreate, window, cx))))),
                    )
                    .child(channel_list)
                    .when(self.saved.iter().any(|p| !self.workspaces.iter().any(|w| w.path == p.path)), |d| d.child(section("Saved projects")).child(saved_list))
                    .child(section("Remote"))
                    .child(
                        div()
                            .id("remote-hosts")
                            .mx(px(8.))
                            .h(px(30.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover_row()))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Hosts, cx)))
                            .child(icon("globe", ICON, theme::text_dim()))
                            .child(div().text_size(px(12.6)).text_color(theme::text_soft()).child("All remote hosts…")),
                    ),
            )
            .child(div().mx(px(12.)).h(px(1.)).bg(theme::hairline()))
            .child(
                div()
                    .id("saved-commands")
                    .mx(px(8.))
                    .my(px(4.))
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover_row()))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Palette, cx)))
                    .child(icon("bookmark", ICON, theme::text_dim()))
                    .child(div().text_size(px(13.5)).text_color(theme::text_dim()).child("Saved commands")),
            )
    }
}

// ---------- floating chrome, drawn inside the glass child windows ----------

pub(crate) type Dispatch = Rc<dyn Fn(Action, &mut App)>;

fn act(d: &Dispatch, a: Action) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let d = d.clone();
    move |_, _, cx| d(a, cx)
}

const CHECK_H: f32 = 28.0;

/// A plain macOS menu item: a check column, the name, an optional shortcut.
fn check_row(id: (&'static str, usize), label: &str, checked: bool, hint: Option<&'static str>, a: Action, d: &Dispatch) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .mx(px(6.))
        .h(px(CHECK_H))
        .pl(px(8.))
        .pr(px(12.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::menu_hover()))
        .on_click(act(d, a))
        .child(div().w(px(20.)).flex_none().when(checked, |c| c.child(icon("check@b", 12., theme::text()))))
        .child(div().flex_1().min_w_0().text_size(px(13.5)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(label.to_string())))
        .when_some(hint, |r, h| r.child(div().text_size(px(12.5)).text_color(theme::text_faint()).child(h)))
}

fn menu_row(id: (&'static str, usize), it: &Item, selected: bool, h: f32, d: &Dispatch) -> gpui::Stateful<gpui::Div> {
    let mut row = div()
        .id(id)
        .mx(px(8.))
        .h(px(h))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded(px(9.))
        .cursor_pointer()
        .on_click(act(d, it.action))
        .child(icon(it.icon, ICON, it.color))
        .child(div().flex_1().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(it.label.clone()));
    // A shortcut you can change shows what it is now, not what it shipped as.
    let hint: Option<SharedString> = match bind_of(&it.action) {
        Some(i) => Some(keys::combo(i)).filter(|c| !c.is_empty()).map(|c| keys::pretty(&c).into()),
        None => it.hint.map(Into::into),
    };
    if let Some(hint) = hint {
        row = row.child(div().text_size(px(12.)).text_color(theme::text_faint()).child(hint));
    }
    if selected { row.bg(theme::menu_selected()) } else { row.hover(|s| s.bg(theme::menu_hover())) }
}

/// A shortcut drawn as little keys (⇧ ⌘ D), like Raycast and Spotlight.
fn keycaps(hint: &str) -> Vec<gpui::AnyElement> {
    let parts: Vec<String> = if hint.chars().all(|c| c.is_ascii_alphabetic()) && hint.len() > 1 {
        vec![hint.to_string()]
    } else {
        hint.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_string()).collect()
    };
    parts
        .into_iter()
        .map(|k| {
            div()
                .h(px(20.))
                .min_w(px(20.))
                .px(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(theme::wash(0.08))
                .border_1()
                .border_color(theme::wash(0.06))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_dim())
                .child(SharedString::from(k))
                .into_any_element()
        })
        .collect()
}

/// A row of the command palette: the icon on a small tinted tile, the name, its keys.
fn pal_row(id: (&'static str, usize), it: &Item, selected: bool, d: &Dispatch) -> gpui::Stateful<gpui::Div> {
    let hint: Option<String> = match bind_of(&it.action) {
        Some(i) => Some(keys::combo(i)).filter(|c| !c.is_empty()).map(|c| keys::pretty(&c)),
        None => it.hint.map(|h| h.to_string()),
    };
    let mut tile = it.color;
    tile.a = 0.16;
    let mut row = div()
        .id(id)
        .mx(px(8.))
        .h(px(PAL_ROW_H))
        .pl(px(8.))
        .pr(px(10.))
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded(px(12.))
        .cursor_pointer()
        .on_click(act(d, it.action))
        .child(div().size(px(28.)).flex_none().rounded(px(8.)).bg(tile).flex().items_center().justify_center().child(icon(&format!("{}@b", it.icon), 15., it.color)))
        .child(div().flex_1().min_w_0().text_size(px(14.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap().overflow_hidden().text_ellipsis().child(it.label.clone()));
    match hint.as_deref() {
        Some("›") => row = row.child(icon("chevron-right@b", 13., theme::text_faint())),
        Some(h) => row = row.child(div().flex().gap(px(3.)).children(keycaps(h))),
        None => {}
    }
    if selected { row.bg(theme::wash(0.10)) } else { row.hover(|s| s.bg(theme::wash(0.05))) }
}

/// A setting's icon: the same thin monochrome line icons as the toolbar, nothing coloured.
fn tile(ic: &str) -> gpui::Div {
    div().size(px(20.)).flex_none().flex().items_center().justify_center().child(icon(&format!("{ic}@b"), 17., theme::ink()))
}

/// The toolbar's capsule material, for every control inside a menu: a faint glass floor and its light rim.
fn capsule() -> gpui::Div {
    let (bg, rim) = if theme::paper() { (gpui::hsla(0., 0., 0., 0.06), gpui::hsla(0., 0., 0., 0.08)) } else { (gpui::hsla(0., 0., 1., 0.07), gpui::hsla(0., 0., 1., 0.10)) };
    div().h(px(CTL_H)).rounded_full().bg(bg).border_1().border_color(rim)
}

const CTL_H: f32 = 26.0;

fn setting_row(ic: &str, label: &str, note: &str, control: impl IntoElement) -> gpui::Div {
    // No explanation: the name says it. A note only shows when something's wrong.
    div()
        .mx(px(8.))
        .h(px(SET_H))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .when(!ic.is_empty(), |d| d.child(tile(ic)))
        .child(
            div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(label.to_string())))
                .when(!note.is_empty(), |d| d.child(div().text_size(px(10.8)).text_color(theme::rec()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(note.to_string())))),
        )
        .child(control)
}

const SET_H: f32 = 36.0;

/// A setting that opens something: lined up with the others, a › on the right.
fn link_row(id: (&'static str, usize), ic: &str, label: &str, a: Action, d: &Dispatch) -> gpui::Stateful<gpui::Div> {
    // No hover box: the press dims it a touch, like a Mac list.
    div()
        .id(id)
        .mx(px(8.))
        .h(px(SET_H))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .active(|s| s.opacity(0.6))
        .on_click(act(d, a))
        .child(tile(ic))
        .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(SharedString::from(label.to_string())))
        .child(icon("chevron-right@b", 12., theme::ink_dim()))
}

/// A person: initials on a colour picked from their name, WhatsApp badge on the corner.
/// WhatsApp contact: the initials plus the green WhatsApp mark.
fn avatar(name: &str, size: f32, hot: bool) -> gpui::Div {
    avatar_mark(name, size, hot, true)
}

fn avatar_mark(name: &str, size: f32, hot: bool, mark: bool) -> gpui::Div {
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let hue = (h % 360) as f32 / 360.0;
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).take(2).collect::<String>().to_uppercase();
    let badge = (size * 0.36).max(9.0);
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .child(
            div()
                .size_full()
                .rounded_full()
                .bg(gpui::linear_gradient(
                    160.,
                    gpui::linear_color_stop(gpui::hsla(hue, 0.55, 0.62, 1.), 0.),
                    gpui::linear_color_stop(gpui::hsla((hue + 0.08) % 1.0, 0.6, 0.42, 1.), 1.),
                ))
                .when(hot, |d| d.border_2().border_color(gpui::rgba(0x25d366ff)))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(size * 0.38))
                .font_weight(FontWeight::BOLD)
                .text_color(gpui::white())
                .child(SharedString::from(if initials.is_empty() { "?".to_string() } else { initials })),
        )
        .when(mark, |d| d.child(
            div()
                .absolute()
                .right(px(-1.))
                .bottom(px(-1.))
                .size(px(badge))
                .rounded_full()
                .bg(gpui::rgba(0x25d366ff))
                .border_2()
                .border_color(gpui::rgba(0x1b1c20ff)),
        ))
}

/// Little object characters with eyes (open-bot-avatar gallery, MIT), one fixed per name.
const BOTS: [&[u8]; 15] = [
    include_bytes!("avatars/book.svg"), include_bytes!("avatars/brain.svg"), include_bytes!("avatars/bull.svg"),
    include_bytes!("avatars/bunny.svg"), include_bytes!("avatars/camera.svg"), include_bytes!("avatars/cat.svg"),
    include_bytes!("avatars/cloud.svg"), include_bytes!("avatars/ghost.svg"), include_bytes!("avatars/magnifier.svg"),
    include_bytes!("avatars/paint-brush.svg"), include_bytes!("avatars/palette.svg"), include_bytes!("avatars/rocket.svg"),
    include_bytes!("avatars/shield.svg"), include_bytes!("avatars/star.svg"), include_bytes!("avatars/witch-hat.svg"),
];

fn bot_index(name: &str) -> usize {
    name.to_lowercase().bytes().fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619)) as usize % BOTS.len()
}

/// A different character for each name in a list: on a clash, the next free one.
fn bot_indices<'a>(names: impl Iterator<Item = &'a str>) -> Vec<usize> {
    let mut used = Vec::new();
    for n in names {
        let mut i = bot_index(n);
        while used.contains(&i) && used.len() < BOTS.len() {
            i = (i + 1) % BOTS.len();
        }
        used.push(i);
    }
    used
}

fn bot_avatar(i: usize, size: f32) -> impl IntoElement {
    static IMGS: std::sync::OnceLock<Vec<std::sync::Arc<gpui::Image>>> = std::sync::OnceLock::new();
    let imgs = IMGS.get_or_init(|| BOTS.iter().map(|b| std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, b.to_vec()))).collect());
    gpui::img(imgs[i % imgs.len()].clone()).size(px(size)).flex_none()
}

/// Text with every @mention lit up.
fn mention_text(text: &str, size: f32) -> gpui::StyledText {
    let mut hl = vec![];
    let mut i = 0;
    while let Some(off) = text[i..].find('@') {
        let start = i + off;
        let end = text[start + 1..].find(|c: char| c.is_whitespace() || ",;:!?()▏".contains(c)).map(|e| start + 1 + e).unwrap_or(text.len());
        if end > start + 1 && (start == 0 || text[..start].ends_with(char::is_whitespace)) {
            hl.push((start..end, gpui::HighlightStyle { color: Some(theme::accent()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
        }
        i = end.max(start + 1);
    }
    let _ = size;
    gpui::StyledText::new(SharedString::from(text.to_string())).with_highlights(hl)
}

fn img_file(f: &str) -> bool {
    let l = f.to_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".heic"].iter().any(|e| l.ends_with(e))
}

fn chip_btn(id: (&'static str, usize), ic: &'static str, on: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    div().id(id).size(px(26.)).flex().items_center().justify_center().rounded(px(7.)).cursor_pointer()
        .hover(|s| s.bg(theme::menu_hover())).active(|s| s.bg(theme::press_row()))
        .on_click(on)
        .child(icon(ic, ICON_SM, theme::text_dim()))
}

/// One message: avatar, name and time, text with @mentions, files, reactions, and the
/// small actions (react, reply). `thread` = shown inside a thread (no "replies" link).
fn chat_msg(v: &Velvet, m: &crate::team::Msg, replies: usize, last_reply: u64, thread: bool, compact: bool, avs: &[(String, usize)], d: &Dispatch) -> gpui::Div {
    let who = m.who();
    let av = avs.iter().find(|a| a.0 == who).map(|a| a.1).unwrap_or_else(|| bot_index(&who));
    let id = m.id;
    let gid = SharedString::from(format!("msg{id}"));
    let mut col = div().flex_1().min_w_0().flex().flex_col().gap(px(3.));
    if !compact {
        col = col.child(
            div().flex().items_baseline().gap(px(8.))
                .child(div().text_size(px(13. * ck())).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(who.clone())))
                .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(clock(m.at)))),
        );
    }
    if !m.text.is_empty() {
        col = col.child(div().text_size(px(13. * ck())).line_height(gpui::relative(1.4)).text_color(theme::text_soft()).child(mention_text(&m.text, 13.)));
    }
    for (fi, f) in m.files.iter().enumerate() {
        let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(f.clone());
        let el = if img_file(f) && std::path::Path::new(f).exists() {
            div().child(gpui::img(PathBuf::from(f)).max_w(px(260.)).max_h(px(180.)).rounded(px(8.)).object_fit(ObjectFit::Contain))
        } else {
            div().h(px(34.)).px(px(10.)).flex().items_center().gap(px(8.)).rounded(px(8.)).border_1().border_color(theme::hairline()).bg(gpui::hsla(0., 0., 1., 0.04))
                .child(icon("file", ICON_SM, theme::text_dim()))
                .child(div().text_size(px(12.)).max_w(px(260.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(name)))
        };
        col = col.child(div().id(("chat-file", (id as usize) << 8 | fi)).cursor_pointer().on_click(act(d, Action::ChanFile(id, fi))).child(el));
    }
    if !m.reactions.is_empty() {
        let mut row = div().flex().flex_wrap().gap(px(4.)).pt(px(2.));
        for (ri, (e, w)) in m.reactions.iter().enumerate() {
            let mine = w.iter().any(|x| x == "you");
            let es: &'static str = EMOJIS.iter().chain(QUICK.iter()).find(|x| **x == e.as_str()).copied().unwrap_or("👍");
            row = row.child(
                div().id(("react", (id as usize) << 8 | ri)).h(px(22.)).px(px(7.)).flex().items_center().gap(px(4.)).rounded_full().cursor_pointer()
                    .bg(if mine { gpui::hsla(0.58, 0.6, 0.55, 0.22) } else { gpui::hsla(0., 0., 1., 0.06) })
                    .border_1().border_color(if mine { gpui::hsla(0.58, 0.7, 0.6, 0.6) } else { gpui::transparent_black() })
                    .hover(|s| s.bg(gpui::hsla(0., 0., 1., 0.12)))
                    .on_click(act(d, Action::ChanReact(id, es)))
                    .child(div().text_size(px(12.)).child(SharedString::from(e.clone())))
                    .child(div().text_size(px(11.)).text_color(theme::text_dim()).child(SharedString::from(w.len().to_string()))),
            );
        }
        col = col.child(row);
    }
    if !thread && replies > 0 {
        col = col.child(
            div().id(("replies", id as usize)).flex().items_center().gap(px(6.)).pt(px(2.)).cursor_pointer()
                .on_click(act(d, Action::ChanThread(Some(id))))
                .child(icon("reply", ICON_SM, theme::accent()))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent()).child(SharedString::from(format!("{replies} {}", if replies == 1 { "reply" } else { "replies" }))))
                .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(format!("last {}", clock(last_reply))))),
        );
    }
    if v.chat_react == Some(id) {
        let mut row = div().flex().flex_wrap().gap(px(2.)).p(px(4.)).mt(px(2.)).rounded(px(9.)).bg(gpui::hsla(0., 0., 1., 0.06));
        for (ei, e) in EMOJIS.iter().enumerate() {
            row = row.child(div().id(("pick", (id as usize) << 8 | ei)).size(px(28.)).flex().items_center().justify_center().rounded(px(6.)).cursor_pointer()
                .hover(|s| s.bg(theme::menu_hover())).on_click(act(d, Action::ChanReact(id, e))).child(div().text_size(px(15.)).child(*e)));
        }
        col = col.child(row);
    }
    // Hover actions, top right: react, reply.
    let actions = div().absolute().top(px(2.)).right(px(6.)).flex().gap(px(2.)).p(px(2.)).rounded(px(8.)).bg(theme::menu_tint()).border_1().border_color(theme::hairline())
        .opacity(if v.chat_react == Some(id) { 1. } else { 0. })
        .group_hover(gid.clone(), |s| s.opacity(1.))
        .child(chip_btn(("m-react", id as usize), "smile", act(d, Action::ChanReactPick(id))))
        .when(!thread, |a| a.child(chip_btn(("m-reply", id as usize), "reply", act(d, Action::ChanThread(Some(id))))));
    // A follow-up from the same person hangs under the first one: no face, no name, the time on hover.
    let side = if compact {
        div().w(px(30. * ck())).pt(px(2.)).flex_none().text_size(px(9.6)).text_color(theme::text_faint()).opacity(0.).group_hover(gid.clone(), |s| s.opacity(1.))
            .child(SharedString::from(clock(m.at).rsplit(' ').next().unwrap_or("").to_string()))
    } else {
        div().pt(px(1.)).child(bot_avatar(av, 30. * ck()))
    };
    div().relative().group(gid).flex().gap(px(10.)).px(px(10.)).py(px(if compact { 2. } else { 7. })).when(!compact, |x| x.mt(px(4.))).rounded(px(10.))
        .hover(|s| s.bg(gpui::hsla(0., 0., 1., 0.03)))
        .child(side)
        .child(col)
        .child(actions)
}

thread_local! {
    /// Width of the chat being drawn: text and faces grow with a bigger window.
    static CHAT_W: std::cell::Cell<f32> = const { std::cell::Cell::new(460.) };
}

/// 1.0 at the usual 460pt; up to 1.22 on a big window, down to 0.92 on a narrow one.
fn ck() -> f32 {
    CHAT_W.with(|w| (0.92 + (w.get() - 400.) / 1000.).clamp(0.92, 1.22))
}

/// "14:05", or "yesterday 14:05", or "12 Nov 14:05".
fn clock(at: u64) -> String {
    let now = crate::team::now_secs();
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    let secs = at as libc::time_t;
    unsafe { libc::localtime_r(&secs, &mut t) };
    let hm = format!("{:02}:{:02}", t.tm_hour, t.tm_min);
    let days = (now / 86400) as i64 - (at / 86400) as i64;
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    match days {
        0 => hm,
        1 => format!("yesterday {hm}"),
        _ => format!("{} {} {hm}", t.tm_mday, MON[t.tm_mon.clamp(0, 11) as usize]),
    }
}

/// The channel, Slack style: header with who's in it, the messages (or one thread), and the composer.
fn chat_panel(v: &Velvet, d: &Dispatch, cx: &App, mini: bool, own_window: bool) -> gpui::AnyElement {
    if !mini {
        let w = v.chan_rect.or(v.last_chan_bounds).map(|b| f32::from(b.size.width)).unwrap_or(460.);
        CHAT_W.with(|c| c.set(w));
    }
    let Ok(r) = v.team.lock() else { return div().into_any_element() };
    let Some(g) = r.groups.iter().find(|g| g.name == v.chan) else {
        return div().size_full().flex().items_center().justify_center().text_color(theme::text_faint()).child("This channel is gone").into_any_element();
    };
    let members: Vec<&Session> = g.members.iter().filter_map(|id| v.session(*id)).collect();
    let thread = v.chat_thread.filter(|t| g.log.iter().any(|m| m.id == *t));

    // One character per person here (you, the members, anyone who posted), never two alike.
    let mut names: Vec<String> = vec!["you".into()];
    for s in &members {
        let t = s.title(cx).to_string();
        if !names.contains(&t) {
            names.push(t);
        }
    }
    for m in &g.log {
        let w = m.who();
        if !names.contains(&w) {
            names.push(w);
        }
    }
    let avs: Vec<(String, usize)> = names.iter().cloned().zip(bot_indices(names.iter().map(|n| n.as_str()))).collect();
    let avs = &avs[..];
    let av_of = |n: &str| avs.iter().find(|a| a.0 == n).map(|a| a.1).unwrap_or_else(|| bot_index(n));

    // Header, like any group chat: the members' faces, the name, who's in it.
    let mut head = div().h(px(60.)).px(px(14.)).flex().items_center().gap(px(11.)).border_b_1().border_color(theme::hairline());
    head = match thread {
        Some(_) => head
            .child(chip_btn(("chat-back", 0), "chevron-left", act(d, Action::ChanThread(None))))
            .child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child("Thread"))
            .child(div().text_size(px(12.)).text_color(theme::text_faint()).child(SharedString::from(g.name.clone()))),
        None => {
            // Group picture: up to three faces overlapping, or a # when nobody's in yet.
            let mut faces = div().relative().w(px(40.)).h(px(40.)).flex_none();
            let shown_faces: Vec<&&Session> = members.iter().take(2).collect();
            if shown_faces.is_empty() {
                faces = faces.rounded_full().bg(gpui::hsla(0., 0., 1., 0.08)).flex().items_center().justify_center().child(icon("hash", ICON, theme::text_dim()));
            } else if shown_faces.len() == 1 {
                faces = faces.child(bot_avatar(av_of(&shown_faces[0].title(cx)), 40.));
            } else {
                let spots: [(f32, f32, f32); 2] = [(0., 0., 27.), (13., 13., 27.)];
                for (k, s) in shown_faces.iter().enumerate() {
                    let (x, y, sz) = spots[k.min(1)];
                    faces = faces.child(div().absolute().left(px(x)).top(px(y)).rounded_full().bg(gpui::rgba(0x2a2a2dff)).border_2().border_color(gpui::rgba(0x252528ff)).child(bot_avatar(av_of(&s.title(cx)), sz)));
                }
            }
            let working = members.iter().filter(|s| s.was_busy).count();
            let who_line = if !g.topic.is_empty() {
                g.topic.clone()
            } else if members.is_empty() {
                "No one here yet, add someone".to_string()
            } else {
                let mut l: Vec<String> = vec!["you".into()];
                l.extend(members.iter().map(|s| s.title(cx).to_string()));
                l.join(", ")
            };
            head.when(v.chat_add || v.chat_edit.is_some(), |h| h.child(chip_btn(("chan-back", 0), "chevron-left", act(d, Action::ChanAddPick))))
            .child(
                div().id("chan-info").flex_1().min_w_0().flex().items_center().gap(px(11.)).cursor_pointer()
                    .on_click(act(d, Action::ChanAddPick))
                    .child(faces)
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                            .child(div().text_size(px(14.6 * ck())).font_weight(FontWeight::BOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(g.name.clone())))
                            .child(
                                div().flex().items_center().gap(px(6.)).min_w_0()
                                    .when(working > 0, |x| x.child(div().flex_none().text_size(px(11.6)).text_color(theme::green()).child(SharedString::from(format!("{working} working ·")))))
                                    .child(div().flex_1().min_w_0().text_size(px(11.6)).text_color(theme::text_faint()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(who_line))),
                            ),
                    ),
            )
            .child(chip_btn(("chan-add", 0), "user-plus", act(d, Action::ChanAddPick)))
        }
    };
    let dh = d.clone();
    head = if own_window {
        head
    } else if mini {
        head.child(chip_btn(("chat-close", 0), "x", act(d, Action::MiniClose)))
    } else {
        head.on_mouse_down(MouseButton::Left, move |_, _, cx| dh(Action::ChanGrab(false), cx))
            .when(v.chan_rect.is_some(), |h| h.child(chip_btn(("chat-dock", 0), "panel-left", act(d, Action::ChanDock))))
            .child(chip_btn(("chat-out", 0), "external", act(d, Action::ChanPopOut)))
            .child(chip_btn(("chat-close", 0), "x", act(d, Action::ToggleMenu(Menu::Channel))))
    };

    // Group info, like a messenger's: name and description, members, add people, delete.
    let picker = (v.chat_add || v.chat_edit.is_some()).then(|| {
        let lbl = |t: String| div().px(px(10.)).pt(px(10.)).pb(px(4.)).text_size(px(10.8)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_faint()).child(SharedString::from(t));
        let row = |id: (&'static str, usize)| div().id(id).h(px(40.)).px(px(12.)).flex().items_center().gap(px(10.)).rounded(px(10.)).cursor_pointer()
            .bg(gpui::hsla(0., 0., 1., 0.045)).mb(px(2.))
            .hover(|s| s.bg(gpui::hsla(0., 0., 1., 0.09))).active(|s| s.bg(gpui::hsla(0., 0., 1., 0.13)));
        let sep = || div().h(px(10.));
        let field = || div().px(px(12.)).h(px(40.)).mb(px(2.)).flex().items_center().rounded(px(8.)).bg(gpui::hsla(0., 0., 1., 0.07)).border_1().border_color(theme::drop_border());
        // Lives in the panel's own glass; sections are just a faint frosted layer.
        let mut box_ = div().id("chan-card").flex_1().min_h_0().overflow_y_scroll().px(px(12.)).py(px(10.)).flex().flex_col();
        // Name and description, tap to change.
        box_ = box_.child(lbl("Group name".into()));
        box_ = if v.chat_edit == Some(true) {
            box_.child(field().id("group-name-field").on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(field_text_sel(&v.chat_edit_buf, "group-name", true, 13.4, v.edit_fresh)))
        } else {
            box_.child(row(("chan-name", 0)).on_click(act(d, Action::ChanEdit(true)))
                .child(div().flex_1().text_size(px(13.4)).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(g.name.clone())))
                .child(icon("pencil", ICON_SM, theme::text_faint())))
        };
        box_ = box_.child(lbl("Description".into()));
        box_ = if v.chat_edit == Some(false) {
            box_.child(field().id("group-topic-field").on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(field_text(&v.chat_edit_buf, "What is this group for?", true, 12.6)))
        } else {
            let empty = g.topic.is_empty();
            box_.child(row(("chan-topic", 0)).on_click(act(d, Action::ChanEdit(false)))
                .child(div().flex_1().min_w_0().text_size(px(12.6)).whitespace_nowrap().overflow_hidden().text_ellipsis()
                    .text_color(if empty { theme::text_faint() } else { theme::text_soft() })
                    .child(SharedString::from(if empty { "Add a description".to_string() } else { g.topic.clone() })))
                .child(icon("pencil", ICON_SM, theme::text_faint())))
        };
        // Members: tap to jump to their pane, x to take them out.
        box_ = box_.child(sep()).child(lbl(format!("{} member{}", members.len() + 1, if members.is_empty() { "" } else { "s" })));
        box_ = box_.child(
            div().h(px(40.)).px(px(12.)).mb(px(2.)).rounded(px(10.)).bg(gpui::hsla(0., 0., 1., 0.045)).flex().items_center().gap(px(10.))
                .child(bot_avatar(av_of("you"), 24.))
                .child(div().flex_1().text_size(px(12.8)).child("you"))
                .child(div().text_size(px(11.)).text_color(theme::text_faint()).child("admin")),
        );
        for s in &members {
            let gid = SharedString::from(format!("mrow{}", s.id));
            let status = if s.was_busy { ("working", theme::green()) } else if s.agent.is_some() { ("idle", theme::text_faint()) } else { ("shell", theme::text_faint()) };
            box_ = box_.child(
                row(("chat-member", s.id as usize)).group(gid.clone()).on_click(act(d, Action::Focus(s.id)))
                    .child(bot_avatar(av_of(&s.title(cx)), 24.))
                    .child(div().flex_1().min_w_0().text_size(px(12.8)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(s.title(cx)))
                    .child(div().text_size(px(11.)).text_color(status.1).child(status.0))
                    .child(
                        div().id(("chat-kick", s.id as usize)).size(px(22.)).flex().items_center().justify_center().rounded(px(6.)).opacity(0.)
                            .group_hover(gid, |x| x.opacity(1.)).hover(|x| x.bg(gpui::rgba(0xd9483b44)))
                            .on_click(act(d, Action::ChanKick(s.id)))
                            .child(icon("x", ICON_SM, theme::text_dim())),
                    ),
            );
        }
        // Add people: a fresh agent (it joins by itself), or a pane that's already open.
        box_ = box_.child(sep()).child(lbl("Add people".into()));
        for &a in &v.agents {
            box_ = box_.child(
                row(("chat-new", a)).on_click(act(d, Action::ChanNewAgent(a)))
                    .child(div().size(px(24.)).flex().items_center().justify_center().child(icon(AGENTS[a].icon, ICON_SM, gpui::rgba(AGENTS[a].color).into())))
                    .child(div().flex_1().text_size(px(12.8)).child(SharedString::from(format!("New {}", AGENTS[a].name))))
                    .child(icon("plus", ICON_SM, theme::text_faint())),
            );
        }
        for s in v.sessions.iter().filter(|s| s.term().is_some() && !g.members.contains(&s.id)) {
            let (ic, col) = s.icon();
            let ws = v.workspaces.iter().find(|w| w.id == s.ws).map(|w| w.label.clone().unwrap_or_else(|| short(&w.path).into())).unwrap_or_default();
            box_ = box_.child(
                row(("chat-pane", s.id as usize)).on_click(act(d, Action::ChanAddPane(s.id)))
                    .child(div().size(px(24.)).flex().items_center().justify_center().child(icon(ic, ICON_SM, col)))
                    .child(div().flex_1().min_w_0().text_size(px(12.8)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(s.title(cx)))
                    .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(ws))),
            );
        }
        box_.child(sep()).child(
            row(("chan-del", 0)).on_click(act(d, Action::ChanDelete))
                .when(v.chat_del, |x| x.bg(gpui::rgba(0xd9483b2a)))
                .child(div().size(px(24.)).flex().items_center().justify_center().child(icon("trash", ICON_SM, gpui::rgba(0xff7a6eff).into())))
                .child(div().text_size(px(12.8)).text_color(gpui::rgba(0xff8a80ff)).child(if v.chat_del { "Tap again to delete the group" } else { "Delete group" })),
        )
    });

    // Messages.
    let mut list = div().flex().flex_col().py(px(8.)).px(px(4.));
    let shown: usize;
    match thread {
        Some(t) => {
            let parent = g.log.iter().find(|m| m.id == t).unwrap();
            let replies: Vec<&crate::team::Msg> = g.log.iter().filter(|m| m.parent == Some(t)).collect();
            shown = replies.len() + 1;
            list = list.child(chat_msg(v, parent, 0, 0, true, false, avs, d)).child(
                div().mx(px(14.)).my(px(6.)).flex().items_center().gap(px(10.))
                    .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(format!("{} {}", replies.len(), if replies.len() == 1 { "reply" } else { "replies" }))))
                    .child(div().flex_1().h(px(1.)).bg(theme::hairline())),
            );
            let mut prev: Option<(String, u64)> = None;
            for m in replies {
                let compact = prev.as_ref().is_some_and(|p| p.0 == m.who() && m.at.saturating_sub(p.1) < 300);
                prev = Some((m.who(), m.at));
                list = list.child(chat_msg(v, m, 0, 0, true, compact, avs, d));
            }
        }
        None => {
            let top: Vec<&crate::team::Msg> = g.log.iter().filter(|m| m.parent.is_none()).collect();
            shown = g.log.len();
            if top.is_empty() {
                list = list.child(div().p(px(24.)).flex().flex_col().items_center().gap(px(6.))
                    .child(icon("hash", 28., theme::text_faint()))
                    .child(div().text_size(px(13.)).text_color(theme::text_dim()).child(SharedString::from(format!("This is the start of {}", g.name))))
                    .child(div().text_size(px(12.)).text_color(theme::text_faint()).child("Write below. @name pings an agent, @all pings everyone.")));
            }
            let mut prev: Option<(String, u64, bool)> = None;
            for m in top.iter().rev().take(200).rev() {
                let rs: Vec<&crate::team::Msg> = g.log.iter().filter(|r| r.parent == Some(m.id)).collect();
                // Same person, within 5 minutes, and the one before has no thread under it.
                let compact = prev.as_ref().is_some_and(|p| p.0 == m.who() && m.at.saturating_sub(p.1) < 300 && !p.2);
                prev = Some((m.who(), m.at, !rs.is_empty()));
                list = list.child(chat_msg(v, m, rs.len(), rs.last().map(|r| r.at).unwrap_or(0), false, compact, avs, d));
            }
        }
    }
    // New messages (or a fresh open): stick to the bottom for a few frames, until the
    // pictures and wrapped lines have their real height.
    if v.chat_len.get() != shown {
        v.chat_len.set(shown);
        v.chat_stick.set(6);
    }
    if v.chat_stick.get() > 0 {
        v.chat_stick.set(v.chat_stick.get() - 1);
        v.chat_scroll.scroll_to_bottom();
    }
    let scroll = div().id("chat-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&v.chat_scroll).child(list);

    // Composer.
    let sugg = {
        drop(r);
        v.chat_suggestions()
    };
    let mut composer = div().mx(px(12.)).mb(px(12.)).flex().flex_col().rounded(px(12.)).border_1().border_color(theme::drop_border()).bg(gpui::hsla(0., 0., 1., 0.05));
    if !sugg.is_empty() {
        let mut box_ = div().p(px(4.)).flex().flex_col().border_b_1().border_color(theme::hairline());
        for (i, (h, pid)) in sugg.iter().enumerate() {
            let name = v.session(*pid).map(|s| s.title(cx)).unwrap_or_else(|| "everyone in the channel".into());
            box_ = box_.child(
                div().id(("sugg", i)).h(px(28.)).px(px(8.)).flex().items_center().gap(px(8.)).rounded(px(7.)).cursor_pointer()
                    .when(i == 0, |s| s.bg(theme::menu_selected()))
                    .hover(|s| s.bg(theme::menu_hover()))
                    .on_click(act(d, Action::ChanMention(i)))
                    .child(icon("at-sign", ICON_SM, theme::accent()))
                    .child(div().text_size(px(12.6)).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(h.clone())))
                    .when(!name.to_lowercase().replace(' ', "-").starts_with(h.as_str()), |s| s.child(div().text_size(px(11.6)).text_color(theme::text_faint()).child(name)))
                    .when(i == 0, |s| s.child(div().flex_1()).child(div().text_size(px(10.5)).text_color(theme::text_faint()).child("Tab"))),
            );
        }
        composer = composer.child(box_);
    }
    if !v.chat_files.is_empty() {
        let mut row = div().px(px(10.)).pt(px(8.)).flex().flex_wrap().gap(px(6.));
        for (i, f) in v.chat_files.iter().enumerate() {
            let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(f.clone());
            row = row.child(
                div().h(px(26.)).pl(px(8.)).pr(px(2.)).flex().items_center().gap(px(6.)).rounded(px(7.)).bg(gpui::hsla(0., 0., 1., 0.07))
                    .child(icon(if img_file(f) { "image" } else { "file" }, ICON_SM, theme::text_dim()))
                    .child(div().text_size(px(11.6)).max_w(px(160.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(name)))
                    .child(chip_btn(("unattach", i), "x", act(d, Action::ChanUnattach(i)))),
            );
        }
        composer = composer.child(row);
    }
    let placeholder = match thread {
        Some(_) => "Reply in thread…".to_string(),
        None => format!("Message {}", v.chan),
    };
    let typed = if v.chat_buf.is_empty() {
        div().flex().items_center().child(div().w(px(1.5)).h(px(16.)).bg(theme::caret())).child(div().ml(px(1.)).text_color(theme::text_faint()).child(SharedString::from(placeholder)))
    } else {
        div().child(mention_text(&format!("{}▏", v.chat_buf), 13.))
    };
    composer = composer.child(div().px(px(12.)).pt(px(10.)).pb(px(6.)).text_size(px(13. * ck())).min_h(px(22.)).child(typed));
    if v.chat_emoji {
        let mut row = div().px(px(8.)).flex().flex_wrap().gap(px(2.));
        for (ei, e) in EMOJIS.iter().enumerate() {
            row = row.child(div().id(("emo", ei)).size(px(28.)).flex().items_center().justify_center().rounded(px(6.)).cursor_pointer()
                .hover(|s| s.bg(theme::menu_hover())).on_click(act(d, Action::ChanEmoji(e))).child(div().text_size(px(15.)).child(*e)));
        }
        composer = composer.child(row);
    }
    let ready = !v.chat_buf.trim().is_empty() || !v.chat_files.is_empty();
    composer = composer.child(
        div().px(px(6.)).pb(px(6.)).flex().items_center().gap(px(2.))
            .child(chip_btn(("c-attach", 0), "paperclip", act(d, Action::ChanAttach)))
            .child(chip_btn(("c-emoji", 0), "smile", act(d, Action::ChanEmojiRow)))
            .child(chip_btn(("c-at", 0), "at-sign", act(d, Action::ChanEmoji("@"))))
            .child(div().flex_1())
            .when(CHAT_W.with(|w| w.get()) >= 400., |r| r.child(div().text_size(px(10.5)).text_color(theme::text_faint()).mr(px(6.)).child("⏎ send · ⇧⏎ space")))
            .child(
                div().id("c-send").size(px(28.)).flex().items_center().justify_center().rounded(px(8.))
                    .bg(if ready { theme::accent() } else { gpui::hsla(0., 0., 1., 0.06) })
                    .when(ready, |s| s.cursor_pointer().hover(|s| s.opacity(0.85)).on_click(act(d, Action::ChanSend)))
                    .child(icon("arrow-up", ICON_SM, if ready { gpui::black() } else { theme::text_faint() })),
            ),
    );

    let dm = d.clone();
    let du = d.clone();
    let df = d.clone();
    let root = div().relative().size_full().flex().flex_col()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| df(Action::ChanFocus, cx))
        .on_mouse_move(move |e: &gpui::MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                dm(Action::ChanDragMove, cx)
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| du(Action::ChanDragEnd, cx))
        .child(head);
    let root = match picker.filter(|_| thread.is_none()) {
        Some(info) => root.child(info),
        None => root.child(scroll).child(composer),
    };
    if mini {
        return root.into_any_element();
    }
    // Corner grip: drag to make it bigger or smaller.
    let dg = d.clone();
    root.child(
        div().id("chan-grip").absolute().right_0().bottom_0().size(px(18.)).cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                dg(Action::ChanGrab(true), cx)
            })
            .child(div().absolute().right(px(5.)).bottom(px(5.)).size(px(7.)).border_r_2().border_b_2().border_color(gpui::hsla(0., 0., 1., 0.22)).rounded_br(px(3.))),
    )
    .into_any_element()
}

fn mouse_on_screen() -> (f64, f64) {
    crate::glass::mouse_on_screen()
}

fn first_name(name: &str) -> String {
    name.split_whitespace().next().unwrap_or(name).to_string()
}

/// Lift for anything that sits "on top" of a track: the Apple knob/thumb shadow.
fn lift() -> Vec<gpui::BoxShadow> {
    vec![
        gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.28), offset: point(px(0.), px(1.)), blur_radius: px(2.5), spread_radius: px(0.) },
        gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.12), offset: point(px(0.), px(0.)), blur_radius: px(0.5), spread_radius: px(0.5) },
    ]
}

fn pill_button(id: &'static str, label: &'static str, on: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    capsule()
        .id(id)
        .min_w(px(76.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(theme::ink())
        .hover(|s| s.bg(gpui::hsla(0., 0., 1., 0.12)).text_color(theme::ink_on()))
        .active(|s| s.opacity(0.7))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .on_click(on)
        .child(label)
}

/// A setting's current value that opens its picker: "Glass ›".
fn value_button(id: &'static str, value: &str, on: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .group(SharedString::from(format!("lit-{id}")))
        .h(px(CTL_H))
        .pl(px(12.))
        .pr(px(8.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded_full()
        .cursor_pointer()
        .active(|s| s.opacity(0.7))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::ink_dim())
        .hover(|s| s.text_color(theme::ink_on()))
        .on_click(on)
        .child(SharedString::from(value.to_string()))
        .child(lit_icon(id, "chevron-right@b", ICON_SM, theme::ink_dim(), true))
}

fn step_button(id: &'static str, ic: &str, on: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(theme::menu_hover()))
        .active(|s| s.bg(theme::press_row()))
        .on_click(on)
        .child(icon(ic, ICON_SM, theme::text_faint()))
}

/// Apple stepper: the value, then one capsule split in − | +. Each half goes quiet at its limit.
fn stepper(ids: (&'static str, &'static str), value: String, can: (bool, bool), minus: Action, plus: Action, d: &Dispatch) -> gpui::Div {
    let half = |id: &'static str, ic: &'static str, ok: bool, a: Action, left: bool| {
        let h = div()
            .id(id)
            .w(px(32.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .group(SharedString::from(format!("lit-{id}")))
            .child(lit_icon(id, &format!("{ic}@b"), ICON_SM, if ok { theme::ink() } else { theme::ink_off() }, ok));
        let h = if left { h.rounded_l_full() } else { h.rounded_r_full() };
        if ok { h.cursor_pointer().active(|s| s.opacity(0.6)).on_click(act(d, a)) } else { h }
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().min_w(px(22.)).text_right().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(SharedString::from(value)))
        .child(
            capsule()
                .flex()
                .items_center()
                .child(half(ids.0, "minus", can.0, minus, true))
                .child(div().w(px(1.)).h(px(12.)).bg(theme::ink_line()))
                .child(half(ids.1, "plus", can.1, plus, false)),
        )
}

/// Apple segmented control: one track, equal segments, a lifted thumb behind the chosen one.
fn segmented(opts: &[(&'static str, bool, Action)], d: &Dispatch) -> gpui::Div {
    segmented_w(opts, 64., d)
}

fn segmented_w(opts: &[(&'static str, bool, Action)], seg_w: f32, d: &Dispatch) -> gpui::Div {
    let mut row = capsule().flex().p(px(2.));
    let sel = opts.iter().position(|o| o.1);
    for (i, (label, on, a)) in opts.iter().enumerate() {
        // Hairline between two unselected neighbours, like AppKit.
        if i > 0 {
            let show = sel != Some(i) && sel != Some(i - 1);
            row = row.child(div().w(px(1.)).my(px(5.)).bg(if show { theme::ink_line() } else { gpui::transparent_black() }));
        }
        let seg = div()
            // Unique per option: several of these live in one menu (tabs, background, mic).
            .id(SharedString::from(format!("seg-{label}")))
            .w(px(seg_w))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM);
        // The chosen one sits on a brighter glass lozenge, like the address field in the toolbar.
        row = row.child(if *on {
            seg.bg(gpui::hsla(0., 0., 1., 0.16)).border_1().border_color(gpui::hsla(0., 0., 1., 0.12)).text_color(theme::ink_on()).child(*label)
        } else {
            seg.cursor_pointer().text_color(theme::ink_dim()).hover(|s| s.text_color(theme::ink_on())).active(|s| s.opacity(0.6)).on_click(act(d, *a)).child(*label)
        });
    }
    row
}

/// Apple switch: green track when on, white knob with a soft shadow.
/// The Mac's switch: a pill that goes blue, the white knob gliding across with a little give.
fn switch(id: &'static str, on: bool, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    let (w, h, k) = (38.0f32, 22.0f32, 18.0f32);
    let off_bg = if theme::paper() { gpui::hsla(0., 0., 0., 0.10) } else { gpui::hsla(0., 0., 1., 0.13) };
    let on_bg: Hsla = gpui::rgba(0x0a84ffff).into();
    let travel = w - k - 4.0;
    // Slide only right after a flip: a menu opening shows the switches already where they are.
    thread_local!(static FLIPS: std::cell::RefCell<std::collections::HashMap<&'static str, (bool, Instant, usize)>> = Default::default());
    let (fresh, n) = FLIPS.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(id).or_insert((on, Instant::now() - std::time::Duration::from_secs(5), 0));
        if e.0 != on {
            *e = (on, Instant::now(), e.2 + 1);
        }
        (e.1.elapsed().as_millis() < 400, e.2)
    });
    let knob = div()
        .absolute()
        .top(px(2.))
        .size(px(k))
        .rounded_full()
        .bg(gpui::white())
        .shadow(vec![
            gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.28), offset: point(px(0.), px(1.)), blur_radius: px(2.5), spread_radius: px(0.) },
            gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.10), offset: point(px(0.), px(0.)), blur_radius: px(0.5), spread_radius: px(0.) },
        ])
        .left(px(if on { 2.0 + travel } else { 2.0 }));
    let knob = if !fresh { knob.into_any_element() } else { knob
        .with_animation(
            SharedString::from(format!("{id}-knob-{n}")),
            gpui::Animation::new(std::time::Duration::from_millis(240)).with_easing(|t: f32| {
                // Ease out with a hair of overshoot, like the real one.
                let c = 1.4f32;
                1.0 + (c + 1.0) * (t - 1.0).powi(3) + c * (t - 1.0).powi(2)
            }),
            move |el, t| {
                let x = if on { 2.0 + travel * t } else { 2.0 + travel * (1.0 - t) };
                el.left(px(x))
            },
        ).into_any_element() };
    let track = div().absolute().inset_0().rounded_full().bg(on_bg).opacity(if on { 1.0 } else { 0.0 });
    let track = if !fresh { track.into_any_element() } else { track
        .with_animation(
            SharedString::from(format!("{id}-track-{n}")),
            gpui::Animation::new(std::time::Duration::from_millis(200)),
            move |el, t| el.opacity(if on { t } else { 1.0 - t }),
        ).into_any_element() };
    div().id(id).relative().w(px(w)).h(px(h)).flex_none().rounded_full().cursor_pointer()
        .bg(off_bg)
        .on_click(f)
        .child(track)
        .child(knob)
}

/// A sub-page's top: ‹ back to the menu it came from, its name in the middle.
fn back_head(title: &str, d: &Dispatch) -> gpui::Div {
    div()
        .relative()
        .h(px(34.))
        .mx(px(8.))
        .mb(px(2.))
        .flex()
        .items_center()
        .justify_center()
        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(title.to_string())))
        .child(
            div()
                .id("menu-back")
                .absolute()
                .left_0()
                .top(px(4.))
                .h(px(26.))
                .pl(px(4.))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(2.))
                .rounded(px(7.))
                .cursor_pointer()
                .text_color(gpui::rgba(0x0a84ffff))
                .active(|s| s.opacity(0.55))
                .on_click(act(d, Action::ToggleMenu(Menu::Settings)))
                .child(icon("chevron-left@b", 14., gpui::rgba(0x0a84ffff).into()))
                .child(div().text_size(px(13.)).child("Settings")),
        )
}

fn menu_head(label: &str) -> gpui::Div {
    div().h(px(28.)).px(px(16.)).flex().items_center().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_faint()).child(SharedString::from(label.to_string()))
}

fn menu_sep() -> gpui::Div {
    div().mx(px(16.)).my(px(4.)).h(px(1.)).bg(theme::hairline())
}

fn usage_block(label: &str, value: u64, of: u64, note: String, warn: bool) -> gpui::Div {
    let frac = if of == 0 { 0.0 } else { (value as f32 / of as f32).clamp(0.0, 1.0) };
    let fill = if warn && frac > 0.8 { theme::attention() } else { theme::text() };
    div()
        .px(px(16.))
        .pt(px(8.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(12.5))
                .child(div().font_weight(FontWeight::MEDIUM).child(SharedString::from(label.to_string())))
                .child(div().text_color(theme::text_dim()).child(SharedString::from(format!("{} tokens", usage::fmt_tokens(value))))),
        )
        .child(
            div().h(px(4.)).w_full().rounded_full().bg(gpui::hsla(0., 0., 1., 0.10)).child(div().h_full().w(gpui::relative(frac.max(0.015))).rounded_full().bg(fill)),
        )
        .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(note)))
}

/// One number from the local logs: the label, the tokens big, a thin bar against your own
/// busiest window (only when there is one to compare with), and a quiet note under it.
fn stat_block(label: &str, value: u64, of: Option<u64>, note: String, tint: gpui::Hsla) -> gpui::Div {
    let frac = of.map(|o| if o == 0 { 0.0 } else { (value as f32 / o as f32).clamp(0.0, 1.0) });
    div()
        .px(px(16.))
        .pt(px(12.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div().flex().items_end().justify_between()
                .child(div().text_size(px(12.)).text_color(theme::text_dim()).child(SharedString::from(label.to_string())))
                .child(div().flex().items_end().gap(px(3.))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(usage::fmt_tokens(value))))
                    .child(div().pb(px(1.)).text_size(px(10.5)).text_color(theme::text_faint()).child("tokens"))),
        )
        .when_some(frac, |d, f| d.child(
            div().h(px(3.)).w_full().rounded_full().bg(gpui::hsla(0., 0., 1., 0.08)).child(div().h_full().w(gpui::relative(f.max(0.02))).rounded_full().bg(tint)),
        ))
        .when(!note.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(note))))
}

/// A bar for a real plan limit, read like Govi: what's left, big and plain.
fn percent_block(label: &str, used: f64, note: String) -> gpui::Div {
    let frac = (used / 100.0).clamp(0.0, 1.0) as f32;
    let left = (100.0 - used).clamp(0.0, 100.0);
    div()
        .px(px(16.))
        .pt(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div().flex().justify_between().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(label.to_string()))
                .child(div().text_color(if used >= 75.0 { level_color(used) } else { theme::text() }).child(SharedString::from(format!("{:.0}% left", left)))),
        )
        .child(div().h(px(5.)).w_full().rounded_full().bg(gpui::hsla(0., 0., 1., 0.10)).child(div().h_full().w(gpui::relative(frac.max(0.02))).rounded_full().bg(level_color(used))))
        .child(div().text_size(px(11.)).text_color(theme::text_dim()).child(SharedString::from(note)))
}

/// The menu-bar popup: a row of channels, then the chosen one, same as the big panel.
pub(crate) fn mini_content(v: &Velvet, d: Dispatch, cx: &App, own_window: bool, width: f32) -> gpui::AnyElement {
    CHAT_W.with(|c| c.set(width));
    let chans: Vec<(String, usize)> = v.team.lock().map(|r| r.groups.iter().map(|g| {
        let seen = g.seen.iter().find(|s| s.0 == 0).map(|s| s.1).unwrap_or(0);
        (g.name.clone(), g.log.len().saturating_sub(seen))
    }).collect()).unwrap_or_default();
    if chans.is_empty() {
        return div().size_full().flex().flex_col().items_center().justify_center().gap(px(8.)).p(px(24.))
            .child(icon("message", 28., theme::text_faint()))
            .child(div().text_size(px(13.4)).font_weight(FontWeight::SEMIBOLD).child("No channels yet"))
            .child(div().text_size(px(12.)).text_color(theme::text_faint()).child("Open Velvet and press + next to Channels."))
            .into_any_element();
    }
    let mut tabs = div().id("mini-tabs").flex_none().h(px(44.)).px(px(10.)).when(own_window, |t| t.pl(px(84.))).flex().items_center().gap(px(6.)).overflow_x_scroll().border_b_1().border_color(theme::hairline());
    for (i, (name, unread)) in chans.iter().enumerate() {
        let on = *name == v.chan;
        tabs = tabs.child(
            div().id(("mini-tab", i)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).flex_none().h(px(28.)).px(px(11.)).flex().items_center().gap(px(6.)).rounded_full().cursor_pointer()
                .bg(if on { gpui::hsla(0., 0., 1., 0.14) } else { gpui::hsla(0., 0., 1., 0.04) })
                .hover(|s| s.bg(gpui::hsla(0., 0., 1., 0.10)))
                .on_click(act(&d, Action::MiniChan(i)))
                .child(div().text_size(px(12.4)).font_weight(if on || *unread > 0 { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .text_color(if on { theme::text() } else { theme::text_soft() }).child(SharedString::from(name.clone())))
                .when(*unread > 0 && !on, |x| x.child(
                    div().h(px(16.)).min_w(px(16.)).px(px(5.)).rounded_full().bg(theme::accent()).flex().items_center().justify_center()
                        .text_size(px(10.)).font_weight(FontWeight::BOLD).text_color(gpui::black()).child(SharedString::from(unread.to_string())),
                )),
        );
    }
    // Popped out, the strip with the tabs is the title bar: drag it to move the window.
    let tabs = tabs.when(own_window, |t| t.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()));
    div().size_full().flex().flex_col().child(tabs).child(div().flex_1().min_h_0().child(chat_panel(v, &d, cx, true, own_window))).into_any_element()
}

pub(crate) fn overlay_content(v: &Velvet, slot: usize, d: Dispatch, cx: &App) -> gpui::AnyElement {
    // Pills and dock read what's behind them: dark ink over a white page, light over a dark one.
    theme::set_on_light(slot <= 3 && crate::glass::is_light(slot));
    let root = div().size_full().font_family(UI_FONT).text_color(theme::text());
    match slot {
        0 => {
            root.flex().items_center().justify_center()
                // Tabs on top there's no sidebar: the same button hides the whole toolbar.
                .child(tb_big("tb-side", if v.config.tabs_top { "panel-top" } else { "panel-left" }, if v.sidebar_open && !v.config.tabs_top { St::On } else { St::Idle }, 0).on_click(act(&d, Action::ToggleSidebar)))
                // The workspace, as its icon beside the sidebar's: a click lists them (with its
                // name and the icon picker), two rename it.
                .when(v.config.tabs_top, |r| {
                    let wi = v.cur_ws();
                    let ic: SharedString = wi.map(|i| ws_icon(&v.workspaces[i]).to_string()).unwrap_or_else(|| "folder".into()).into();
                    let editing = v.editing.as_ref().filter(|e| e.2 == EditKind::Ws && wi.is_some_and(|i| v.workspaces[i].id == e.0)).map(|e| e.1.clone());
                    let on = v.menu == Menu::Groups;
                    let dd = d.clone();
                    let btn = match editing {
                        Some(buf) => div().id("tb-ws").h(px(TB_SIZE)).pl(px(6.)).pr(px(10.)).flex().items_center().child(div().w(px(130.)).child(field_text_sel(&buf, "Name", true, 13., v.edit_fresh))),
                        None => tb_big("tb-ws", &ic, if on { St::On } else { St::Idle }, 0)
                            .on_click(move |ev: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                dd(if ev.click_count() >= 2 { Action::RenameWs } else { Action::ToggleMenu(Menu::Groups) }, cx)
                            }),
                    };
                    r.justify_start().pl(px(3.)).child(btn)
                })
                .into_any_element()
        }
        crate::overlay::PILL_SLOT => {
            let Some(id) = v.pill_on.or(v.pill_gone) else { return root.into_any_element() };
            let floating = v.is_float(id);
            let zoomed = v.cur_ws().is_some_and(|w| v.workspaces[w].zoom == Some(id));
            let lg: SharedString = "pill-lights".into();
            let dg = d.clone();
            let ink = theme::icon();
            let ds = d.clone();
            root.flex().items_center().justify_end().gap(px(2.)).pl(px(4.)).pr(px(10.))
                // Hold and slide: the pill moves along the top, out of the page's way.
                .child(head_button(("pl-slide", 0), "move-h", ink).cursor_ew_resize().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    ds(Action::Pill(5), cx)
                }))
                .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(gpui::hsla(0., 0., 1., 0.14)))
                // Hold and drag: the page goes wherever you drop it.
                .child(head_button(("pl-grab", 0), "move", ink).cursor_grab().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    dg(Action::Pill(0), cx)
                }))
                .when(!floating, |r| r.child(head_button(("pl-pip", 0), "pip", ink).on_click(act(&d, Action::Pill(1)))))
                .child(
                    div().id("pl-lights").group(lg.clone()).flex().items_center().gap(px(8.)).pl(px(6.))
                        .child(light(("pl-x", 0), "x", RED, &lg).on_click(act(&d, Action::Pill(2))))
                        .child(light(("pl-min", 0), "minus", YELLOW, &lg).on_click(act(&d, Action::Pill(3))))
                        .child(light(("pl-max", 0), if floating { "square" } else if zoomed { "minimize" } else { "maximize" }, GREEN, &lg).on_click(act(&d, Action::Pill(4)))),
                )
                .into_any_element()
        }
        10 => {
            root.flex().items_center().justify_center()
                .child(tb_big("tb-cmd", "command", if v.menu == Menu::Palette { St::On } else { St::Idle }, 0).on_click(act(&d, Action::ToggleMenu(Menu::Palette))))
                .into_any_element()
        }
        1 => {
            // A browser in front (tabs on top): the arrows walk the page's history, like Safari.
            let page = v.config.tabs_top.then(|| v.addr_web()).flatten().and_then(|id| match &v.session(id)?.kind {
                Kind::Web(w) => Some((w.can_back(), w.can_forward())),
                _ => None,
            });
            let (mut back, mut fwd) = match page {
                Some((cb, cf)) => {
                    let mut back = tb_big("tb-back", "chevron-left", if cb { St::Idle } else { St::Off }, 0);
                    let mut fwd = tb_big("tb-fwd", "chevron-right", if cf { St::Idle } else { St::Off }, 0);
                    if cb {
                        back = back.on_click(act(&d, Action::WebNav(-1)));
                    }
                    if cf {
                        fwd = fwd.on_click(act(&d, Action::WebNav(1)));
                    }
                    (back, fwd)
                }
                None => {
                    // Nothing to flip between with a single terminal: the arrows say so.
                    let st = if v.sessions.len() > 1 { St::Idle } else { St::Off };
                    (tb_big("tb-back", "chevron-left", st, 0), tb_big("tb-fwd", "chevron-right", st, 0))
                }
            };
            if page.is_none() && v.sessions.len() > 1 {
                back = back.on_click(act(&d, Action::Prev));
                fwd = fwd.on_click(act(&d, Action::Next));
            }
            root.flex().items_center().justify_center()
                .child(back)
                .child(div().w(px(1.)).h(px(14.)).bg(theme::ink_line()))
                .child(fwd)
                .into_any_element()
        }
        2 => {
            // The bell lights up (with a count) when an agent finished in a pane you're not on;
            // otherwise it's off, so a click that would do nothing isn't offered.
            let waiting = v.sessions.iter().filter(|s| s.attention).count();
            let mut bell = tb_big("tb-bell", "bell", if waiting > 0 { St::Idle } else { St::Off }, waiting);
            if waiting > 0 {
                bell = bell.on_click(act(&d, Action::Bell));
            }
            let on = |b: bool| if b { St::On } else { St::Idle };
            root.flex().items_center().justify_center()
                .child(bell)
                .child(download_button(v, &d))
                .child(tb_big("tb-new", "plus", on(matches!(v.menu, Menu::Plus | Menu::Templates | Menu::Hosts)), 0).on_click(act(&d, Action::ToggleMenu(Menu::Plus))))
                .child(tb_big("tb-canvas", "canvas", on(v.board_on()), 0).on_click(act(&d, Action::Canvas)))
                .child(tb_big("tb-full", "scan", on(v.fullscreen), 0).on_click(act(&d, Action::Fullscreen)))
                .child(tb_big("tb-prefs", "sliders", on(matches!(v.menu, Menu::Settings | Menu::Keys | Menu::Sounds(_))), 0).on_click(act(&d, Action::ToggleMenu(Menu::Settings))))
                .into_any_element()
        }
        3 => {
            let t = v.started.elapsed().as_secs_f32();
            let (rec, busy) = match v.voice.state {
                voice::State::Recording { .. } => (true, false),
                _ => (false, v.voice.busy > 0),
            };
            let mic_ring = canvas(|_, _, _| {}, move |b, _, window, _| {
                let c = b.center();
                if rec {
                    let a = 0.35 + 0.35 * (t * 5.0).sin().abs();
                    arc(c, 15.0, 0.0, 360.0, 2.0, theme::rec().opacity(a), window);
                } else if busy {
                    arc(c, 15.0, 0.0, 360.0, 1.5, gpui::hsla(0., 0., 1., 0.12), window);
                    arc(c, 15.0, t * 360.0, 110.0, 2.0, theme::accent(), window);
                }
            })
            .absolute()
            .size_full();
            let mic = div()
                .id("dock-mic")
                .group("lit-dock-mic")
                .relative()
                .size(px(TB_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(|s| s.opacity(1.0))
                .active(|s| s.opacity(0.7))
                .when(rec, |s| s.bg(theme::rec().opacity(0.18)))
                .when(!v.config.mic_hold, |m| m.on_click(act(&d, Action::Voice)))
                .when(v.config.mic_hold, |m| {
                    let (d1, d2, d3) = (d.clone(), d.clone(), d.clone());
                    m.on_mouse_down(MouseButton::Left, move |_, _, cx| d1(Action::VoiceDown, cx))
                        .on_mouse_up(MouseButton::Left, move |_, _, cx| d2(Action::VoiceUp, cx))
                        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| d3(Action::VoiceUp, cx))
                })
                .child(mic_ring)
                .child(if rec { duo("mic", TB_ICON, theme::rec()).into_any_element() } else if busy { icon("mic@b", TB_ICON, theme::accent()).into_any_element() } else { lit_icon("dock-mic", "mic@b", TB_ICON, theme::ink(), true) });
            let cf = &v.config;
            let mut row = div().flex().items_center().gap(px(4.))
                // The palette lives in the toolbar now (⌘): the dock keeps the bug, the mic, the agents
                // (each one can be hidden in the settings).
                .when(cf.dock_bug, |r| r.child(tb_big("dock-bug", "bug", if v.menu == Menu::Issues { St::On } else { St::Idle }, issues::open_count()).on_click(act(&d, Action::ToggleMenu(Menu::Issues)))))
                .when(cf.dock_mic, |r| r.child(mic))
                .when((cf.dock_bug || cf.dock_mic) && cf.dock_agents, |r| r.child(div().w(px(1.)).h(px(20.)).bg(theme::ink_line())));
            for (i, chip) in v.chips.iter().enumerate().filter(|_| cf.dock_agents) {
                let ag = &AGENTS[chip.src.agent];
                let s = v.session(chip.pane);
                let working = s.is_some_and(|s| s.was_busy);
                let attention = s.is_some_and(|s| s.attention);
                let focused = chip.pane == v.active;
                let hovered = v.usage_chip == Some(i);
                let pct = v.card_for(&chip.src).and_then(|c| used_pct(&c.meter));
                let track = theme::ink_track(focused);
                let ring = canvas(|_, _, _| {}, move |b, _, window, _| {
                    let c = b.center();
                    arc(c, 15.0, 0.0, 360.0, 2.0, track, window);
                    if let Some(p) = pct {
                        // Fills clockwise from the top as the plan gets used.
                        let sweep = (p as f32 / 100.0).clamp(0.0, 1.0) * 360.0;
                        if sweep > 0.5 {
                            arc(c, 15.0, -90.0, sweep, 2.0, level_color(p), window);
                        }
                    }
                    if working {
                        // A bright comet running round the ring while the agent works.
                        arc(c, 15.0, t * 300.0, 70.0, 2.0, theme::accent(), window);
                    }
                })
                .absolute()
                .size_full();
                let face = match (hovered, pct) {
                    // Just the number: "84%" doesn't fit inside a 24 px ring.
                    (true, Some(p)) => div()
                        .text_size(px(if p >= 99.5 { 8.5 } else { 10. }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(level_color(p))
                        .child(SharedString::from(format!("{:.0}", p)))
                        .into_any_element(),
                    _ => icon(ag.icon, 18., if focused { theme::ink_on() } else { theme::ink_dim() }).into_any_element(),
                };
                let dh = d.clone();
                let mut btn = div()
                    .id(("dock-chip", i))
                    .relative()
                    .size(px(TB_SIZE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.opacity(1.0))
                    .active(|s| s.opacity(0.7))
                    .on_click(act(&d, Action::Focus(chip.pane)))
                    .on_hover(move |h, _, cx| dh(Action::Usage(i, *h), cx))
                    .child(ring)
                    .child(face);
                if attention {
                    // A badge sitting on the ring's corner, cut out from it by a dark edge.
                    btn = btn.child(div().absolute().top(px(-1.)).right(px(-1.)).size(px(9.)).rounded_full().bg(theme::attention()).border_2().border_color(gpui::hsla(0., 0., 0.09, 1.)));
                }
                row = row.child(btn);
            }
            let plus_on = v.menu == Menu::Agents;
            row = row.when(cf.dock_agents, |row| row.child(
                div()
                    .id("dock-plus")
                    .group("lit-dock-plus")
                    .relative()
                    .size(px(TB_SIZE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .when(plus_on, |s| s.child(div().absolute().bottom(px(1.)).left(px(TB_SIZE / 2.0 - 1.5)).size(px(3.)).rounded_full().bg(theme::ink_on())))
                    .hover(|s| s.opacity(1.0))
                    .active(|s| s.opacity(0.7))
                    .on_click(act(&d, Action::ToggleMenu(Menu::Agents)))
                    .child(lit_icon("dock-plus", "plus@b", TB_ICON, if plus_on { theme::ink_on() } else { theme::ink() }, true)),
            ));
            root.flex().items_center().px(px(3.)).child(row).into_any_element()
        }
        5 => {
            // Minimized panes, as pills beside the dock.
            let mut row = div().flex().items_center().gap(px(4.)).px(px(4.));
            for (i, id) in v.minimized().into_iter().enumerate() {
                let Some(s) = v.session(id) else { continue };
                let (ic, col) = s.icon();
                row = row.child(
                    div()
                        .id(("mini", i))
                        .w(px(MINI_W))
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(gpui::hsla(0., 0., 1., 0.06))
                        .hover(|s| s.bg(theme::hover_row()))
                        .active(|s| s.bg(theme::press_row()))
                        .on_click(act(&d, Action::Restore(id)))
                        .child(icon("square", ICON_SM, theme::text_dim()))
                        .child(icon(ic, ICON, col))
                        .child(div().flex_1().min_w_0().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).whitespace_nowrap().overflow_hidden().text_ellipsis().child(s.title(cx))),
                );
            }
            root.flex().items_center().child(row).into_any_element()
        }
        6 => {
            let Some(chip) = v.usage_chip.and_then(|i| v.chips.get(i)) else { return div().into_any_element() };
            let ag = &AGENTS[chip.src.agent];
            let title: SharedString = v.session(chip.pane).and_then(|s| s.name.clone()).unwrap_or_else(|| ag.name.into());
            let account = if chip.src.dir.as_os_str().is_empty() { String::new() } else { usage::account_label(&chip.src.dir) };
            // A thumbnail of the screen with this pane lit: which of the two Claudes is this?
            let map = v.layout_map(chip.pane);
            let minimap = canvas(|_, _, _| {}, move |b, _, window, _| {
                let Some(first) = map.first() else { return };
                let mut lo = first.0.origin;
                let mut hi = first.0.bottom_right();
                for (r, _) in &map {
                    lo = point(lo.x.min(r.origin.x), lo.y.min(r.origin.y));
                    hi = point(hi.x.max(r.right()), hi.y.max(r.bottom()));
                }
                let (w, h) = (f32::from(hi.x - lo.x).max(1.0), f32::from(hi.y - lo.y).max(1.0));
                let k = (f32::from(b.size.width) / w).min(f32::from(b.size.height) / h);
                let off = point(b.origin.x + (b.size.width - px(w * k)) / 2.0, b.origin.y + (b.size.height - px(h * k)) / 2.0);
                for (r, lit) in &map {
                    let o = point(off.x + (r.origin.x - lo.x) * k + px(1.), off.y + (r.origin.y - lo.y) * k + px(1.));
                    let sz = gpui::size((r.size.width * k - px(2.)).max(px(2.)), (r.size.height * k - px(2.)).max(px(2.)));
                    let q = Bounds::new(o, sz);
                    if *lit {
                        window.paint_quad(gpui::fill(q, gpui::hsla(0., 0., 1., 0.85)).corner_radii(px(2.)));
                    } else {
                        window.paint_quad(gpui::outline(q, gpui::hsla(0., 0., 1., 0.22), gpui::BorderStyle::Solid).corner_radii(px(2.)));
                    }
                }
            })
            .w(px(30.))
            .h(px(20.))
            .flex_none();
            // Who: the agent's mark on a soft tile, its name, the account under it.
            let tint: gpui::Hsla = gpui::rgba(ag.color).into();
            let mut card = div().flex().flex_col().pt(px(14.)).child(
                div().px(px(16.)).h(px(34.)).flex().items_center().gap(px(10.))
                    .child(div().flex_none().size(px(30.)).rounded(px(9.)).bg(tint.opacity(0.14)).flex().items_center().justify_center().child(icon(ag.icon, 17., tint)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                        .child(div().min_w_0().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                        .when(!account.is_empty(), |d| d.child(
                            div().min_w_0().text_size(px(11.)).text_color(theme::text_faint()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(account)),
                        )))
                    .child(minimap),
            ).child(div().mx(px(16.)).mt(px(12.)).h(px(1.)).bg(theme::hairline()));
            match v.card_for(&chip.src).map(|c| &c.meter) {
                None => {
                    card = card.child(div().px(px(14.)).pt(px(10.)).text_size(px(11.5)).text_color(theme::text_faint()).child("Reading your plan…"));
                }
                Some(Meter::Claude(_, Some(l))) => {
                    if let Some((p, r)) = l.five {
                        card = card.child(percent_block("5-hour limit", p, usage::resets_in(r)));
                    }
                    if let Some((p, r)) = l.week {
                        card = card.child(percent_block("Weekly limit", p, usage::resets_in_long(r)));
                    }
                }
                Some(Meter::Claude(u, None)) => {
                    // Offline or logged out: fall back to what the local logs say.
                    let reset = u.window_reset.map(usage::resets_in).unwrap_or_else(|| "No window open".into());
                    // No plan numbers (offline or logged out): what the local logs say, read plainly.
                    let week_note = if u.last_week == 0 {
                        String::new()
                    } else {
                        let d = (u.week as f64 / u.last_week as f64 - 1.0) * 100.0;
                        if d.abs() < 1.0 { "Same as last week".into() } else { format!("{:+.0}% vs last week", d) }
                    };
                    card = card
                        .child(stat_block("This 5-hour window", u.window, Some(u.window_peak.max(u.window)), reset, tint))
                        .child(stat_block("Last 7 days", u.week, None, week_note, tint));
                }
                Some(Meter::Codex(x)) => {
                    for l in [x.primary, x.secondary].into_iter().flatten() {
                        card = card.child(percent_block(&usage::window_name(l.1), l.0, if l.2 > 0 { usage::resets_in_long(l.2) } else { String::new() }));
                    }
                    if x.primary.is_none() && x.secondary.is_none() {
                        card = card.child(usage_block("Last 7 days", x.week, x.week.max(1), String::new(), false));
                    }
                }
                Some(Meter::Nothing) => {
                    card = card.child(div().px(px(14.)).pt(px(10.)).text_size(px(11.5)).text_color(theme::text_faint()).child("This CLI doesn't share its limits"));
                }
            }
            root.rounded(px(16.)).bg(theme::menu_tint()).overflow_hidden().child(card).into_any_element()
        }
        _ => {
            // menu_view: also the menu that just closed, while it fades out.
            if v.menu_view == Menu::Channel {
                return root.rounded(px(MENU_R)).bg(theme::menu_tint()).overflow_hidden().child(chat_panel(v, &d, cx, false, false)).into_any_element();
            }
            let mut body = div().flex().flex_col().pt(px(6.));
            match v.menu_view {
                Menu::Plus => {
                    let git = git_root(&v.active_cwd(cx)).is_some();
                    let top = [
                        Item { label: "New workspace".into(), icon: "terminal", color: theme::icon(), hint: Some("⌘T"), action: Action::NewTerminal },
                        Item { label: "Project templates…".into(), icon: "template", color: theme::icon(), hint: None, action: Action::ToggleMenu(Menu::Templates) },
                    ];
                    for (i, it) in top.iter().enumerate() {
                        body = body.child(menu_row(("plus", i), it, false, ROW_H, &d));
                    }
                    body = body.child(menu_sep()).child(menu_head("Start an agent"));
                    // Task label: names the agent's pane (and its worktree branch).
                    body = body.child(
                        div()
                            .id("task-label")
                            .mx(px(10.))
                            .h(px(30.))
                            .mb(px(4.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(8.))
                            .bg(gpui::hsla(0., 0., 1., 0.05))
                            .border_1()
                            .border_color(if v.label_editing { theme::drop_border() } else { theme::hairline() })
                            .cursor_text()
                            .on_click(act(&d, Action::EditLabel))
                            .child(icon("tag", ICON, theme::text_faint()))
                            .child(field_text_sel(&v.label, "Task label (optional)", v.label_editing, 12.8, v.label_editing && v.edit_fresh)),
                    );
                    let on = v.worktree && git;
                    body = body.child(
                        div()
                            .id("worktree")
                            .mx(px(6.))
                            .h(px(42.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::menu_hover()))
                            .on_click(act(&d, Action::Worktree))
                            .child(icon("git-branch", ICON, if git { theme::icon() } else { theme::text_faint() }))
                            .child(
                                div().flex_1().flex().flex_col()
                                    .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(if git { theme::text() } else { theme::text_dim() }).child("In a new worktree"))
                                    .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(if git { "Each agent on its own branch" } else { "Open a Git project to use worktrees" })),
                            )
                            .child(
                                div().w(px(30.)).h(px(18.)).rounded_full().p(px(2.)).flex().when(on, |d| d.justify_end())
                                    .bg(if on { theme::green() } else { gpui::hsla(0., 0., 1., 0.16) })
                                    .child(div().size(px(14.)).rounded_full().bg(gpui::white())),
                            ),
                    );
                    for (a, ag) in AGENTS.iter().enumerate() {
                        let mut it = Velvet::agent_item(a);
                        if !v.agents.contains(&a) {
                            it.hint = Some("Set up…");
                            it.color = theme::text_dim();
                        }
                        let _ = ag;
                        body = body.child(menu_row(("agent", a), &it, false, ROW_H, &d));
                    }
                    body = body.child(menu_sep()).child(menu_head("Connect to a remote host"));
                    let remote = [
                        Item { label: "Browser".into(), icon: "globe", color: theme::blue(), hint: Some("⇧⌘B"), action: Action::Browser },
                        Item { label: "Editor".into(), icon: "file-code", color: theme::icon(), hint: Some("⇧⌘E"), action: Action::Editor },
                        Item { label: "Remote hosts…".into(), icon: "server", color: theme::icon(), hint: Some("⇧⌘R"), action: Action::ToggleMenu(Menu::Hosts) },
                    ];
                    for (i, it) in remote.iter().enumerate() {
                        body = body.child(menu_row(("remote", i), it, false, ROW_H, &d));
                    }
                    body = body.child(menu_sep()).child(menu_row(("plus-add", 0), &Item { label: "Add project…".into(), icon: "folder-plus", color: theme::icon(), hint: None, action: Action::AddProject }, false, ROW_H, &d));
                }
                Menu::Templates => {
                    body = body.child(menu_head(if v.label.trim().is_empty() { "New project in ~/Programação" } else { "New project (named by the task label)" }));
                    for (i, t) in TEMPLATES.iter().enumerate() {
                        let it = Item { label: t.name.into(), icon: t.icon, color: theme::icon(), hint: None, action: Action::Template(i) };
                        body = body.child(menu_row(("tpl", i), &it, false, ROW_H, &d));
                    }
                }
                Menu::Hosts => {
                    body = body.child(menu_head("Hosts in ~/.ssh/config"));
                    if v.hosts.is_empty() {
                        body = body.child(div().h(px(ROW_H)).px(px(16.)).flex().items_center().text_size(px(13.)).text_color(theme::text_faint()).child("No hosts yet"));
                    }
                    for (i, h) in v.hosts.iter().enumerate() {
                        let it = Item { label: h.clone().into(), icon: "server", color: theme::icon(), hint: Some("ssh"), action: Action::Host(i) };
                        body = body.child(menu_row(("host", i), &it, false, ROW_H, &d));
                    }
                    body = body.child(menu_sep()).child(menu_row(("host-new", 0), &Item { label: "Browse hosts in the palette".into(), icon: "search", color: theme::icon(), hint: None, action: Action::ToggleMenu(Menu::Palette) }, false, ROW_H, &d));
                }
                Menu::Palette => {
                    let items = v.palette_items();
                    body = div()
                        .relative()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(
                            div().h(px(60.)).px(px(20.)).flex().items_center().gap(px(12.))
                                .child(icon("search@b", 19., theme::text_dim()))
                                .children(flow_chips(v))
                                .child(field_text_sel(&v.query, flow_placeholder(v), true, 18., v.edit_fresh).flex_1()),
                        )
                        .child(div().mx(px(16.)).h(px(1.)).bg(theme::wash(0.07)))
                        .child(div().h(px(6.)));
                    if items.is_empty() {
                        body = body.child(div().h(px(PAL_ROW_H)).pl(px(16. + ICON + 10.)).flex().items_center().text_size(px(13.5)).text_color(theme::text_faint()).child("Nothing found"));
                    }
                    let start = v.sel.saturating_sub(PAL_ROWS - 1);
                    for (i, it) in items.iter().enumerate().skip(start).take(PAL_ROWS) {
                        let hd = d.clone();
                        body = body.child(pal_row(("pal", i), it, i == v.sel, &d).on_hover(move |h, _, cx| {
                            if *h {
                                hd(Action::PalSel(i), cx);
                            }
                        }));
                    }
                    body = body.child(
                        div().absolute().bottom_0().left_0().right_0().h(px(38.)).px(px(16.)).flex().items_center().gap(px(14.))
                            .border_t_1().border_color(theme::wash(0.07))
                            .text_size(px(11.5)).text_color(theme::text_faint())
                            .child(div().flex().items_center().gap(px(6.)).child(div().flex().children(keycaps("↩"))).child("Run"))
                            .child(div().flex().items_center().gap(px(6.)).child(div().flex().gap(px(3.)).children(keycaps("↑↓"))).child("Choose"))
                            .child(div().flex().items_center().gap(px(6.)).child(div().flex().children(keycaps("esc"))).child("Close"))
                            .child(div().flex_1())
                            .child(div().flex().items_center().gap(px(6.))
                                .child(div().size(px(6.)).rounded_full().bg(if v.wa_paired { theme::green() } else { theme::text_faint() }))
                                .child(if v.wa_paired { "WhatsApp ready" } else { "WhatsApp not connected" })),
                    );
                }
                Menu::Session(id) => {
                    let title = v.session(id).map(|s| s.title(cx)).unwrap_or_default();
                    body = body.child(menu_row(("sm-rename", 0), &Item { label: "Rename".into(), icon: "pencil", color: theme::icon(), hint: None, action: Action::RenameId(id) }, false, ROW_H, &d));
                    if v.menu_target.is_some() {
                        body = body.child(menu_sep()).child(menu_head(&format!("Put “{}” on the…", title)));
                        let sides = [("Right", "half-right", Dir::Row, true), ("Left", "half-left", Dir::Row, false), ("Top", "half-top", Dir::Col, false), ("Bottom", "half-bottom", Dir::Col, true)];
                        for (i, (l, ic, dir, after)) in sides.into_iter().enumerate() {
                            body = body.child(menu_row(("sm-side", i), &Item { label: l.into(), icon: ic, color: theme::icon(), hint: None, action: Action::Place(id, dir, after) }, false, ROW_H, &d));
                        }
                    }
                    body = body
                        .child(menu_sep())
                        .child(menu_row(("sm-float", 0), &Item { label: "Float".into(), icon: "move", color: theme::icon(), hint: None, action: Action::FloatId(id) }, false, ROW_H, &d))
                        .child(menu_row(("sm-close", 0), &Item { label: "Close terminal".into(), icon: "x", color: theme::rec(), hint: Some("⌘W"), action: Action::CloseId(id) }, false, ROW_H, &d));
                }
                Menu::Settings => {
                    let c = &v.config;
                    // Mac-plain: one line per setting, its control on the right, groups split by a hairline.
                    body = body
                        .child(setting_row("columns", "Tabs", "", segmented(&[("Side", !c.tabs_top, Action::TabsTop(false)), ("Top", c.tabs_top, Action::TabsTop(true))], &d)))
                        .child(setting_row("image", "Background", "", segmented_w(&[
                            ("Black", c.backdrop == "black", Action::Backdrop("black")),
                            ("Glass", c.backdrop == "glass", Action::Backdrop("glass")),
                            ("White", c.backdrop == "white", Action::Backdrop("white")),
                            ("Photo", c.backdrop == "photo", Action::Backdrop("photo")),
                        ], 46., &d)))
                        .when(c.backdrop == "photo", |b| b.child(setting_row("folder", "Picture", "", pill_button("set-photo", "Change…", act(&d, Action::PickPhoto)))))
                        .child(menu_sep())
                        .child(setting_row("terminal", "Text size", "",
                            stepper(("font-minus", "font-plus"), format!("{}", c.font_size as i32), (c.font_size > 9.0, c.font_size < 24.0), Action::FontSize(-1), Action::FontSize(1), &d)))
                        .child(setting_row("copy", "Messages to copy", "",
                            stepper(("set-minus", "set-plus"), c.copy_messages.to_string(), (c.copy_messages > 1, c.copy_messages < 200), Action::CopyCount(-1), Action::CopyCount(1), &d)))
                        .child(setting_row("mic", "Microphone", "",
                            segmented(&[("Hold", c.mic_hold, Action::MicHold(true)), ("Toggle", !c.mic_hold, Action::MicHold(false))], &d)))
                        .child(menu_sep())
                        .child(setting_row("volume", "Done sound", "", value_button("set-snd-done", &c.sound_done, act(&d, Action::ToggleMenu(Menu::Sounds(false))))))
                        .child(setting_row("bell", "Alert sound", "", value_button("set-snd-ask", &c.sound_ask, act(&d, Action::ToggleMenu(Menu::Sounds(true))))))
                        .child(setting_row("bounce", "Dock bounce", "", switch("set-notify", c.notify, act(&d, Action::Notify(!c.notify)))))
                        .child(menu_sep())
                        // The dock at the bottom: each part on/off (all off = no dock).
                        .child(setting_row("bug", "Dock: bug button", "", switch("set-dock-bug", c.dock_bug, act(&d, Action::DockItem(0)))))
                        .child(setting_row("mic", "Dock: microphone", "", switch("set-dock-mic", c.dock_mic, act(&d, Action::DockItem(1)))))
                        .child(setting_row("claude", "Dock: agents", "", switch("set-dock-agents", c.dock_agents, act(&d, Action::DockItem(2)))))
                        .child(menu_sep());
                    let on = v.remote.is_some();
                    let note = v.remote_err.clone().unwrap_or_default();
                    body = body.child(setting_row("phone", "iPhone remote", &note, switch("set-remote", on, act(&d, Action::Remote(!on)))));
                    let away = v.tunnel.is_some();
                    let away_note = v.tunnel_err.clone().unwrap_or_else(|| if away && v.tunnel_qr.is_none() { "Connecting…".into() } else { String::new() });
                    body = body.child(setting_row("globe", "Away from home", &away_note, switch("set-tunnel", away, act(&d, Action::Tunnel(!away)))));
                    // Away from home shows the tunnel's QR (works from anywhere) instead of the Wi-Fi one.
                    let shown = if away { v.tunnel_qr.clone() } else { v.remote_qr.clone().filter(|_| on) };
                    if let Some((w, dark, url)) = shown {
                        let qr = canvas(|_, _, _| {}, move |b, _, window, _| {
                            // White card with a quiet zone, square modules.
                            window.paint_quad(gpui::fill(b, gpui::white()).corner_radii(px(12.)));
                            let n = w as f32 + 4.0;
                            let m = (f32::from(b.size.width) / n).floor();
                            let off = (f32::from(b.size.width) - m * w as f32) / 2.0;
                            for (i, &dk) in dark.iter().enumerate() {
                                if dk {
                                    let (x, y) = ((i % w) as f32, (i / w) as f32);
                                    window.paint_quad(gpui::fill(
                                        Bounds::new(point(b.origin.x + px(off + x * m), b.origin.y + px(off + y * m)), gpui::size(px(m), px(m))),
                                        gpui::black(),
                                    ));
                                }
                            }
                        })
                        .size(px(QR_BOX));
                        let host = url.trim_start_matches("http://").trim_start_matches("https://").split('/').next().unwrap_or("").to_string();
                        let where_ = if away { "anywhere · Mac stays awake" } else { "same Wi-Fi or Tailscale" };
                        body = body.child(
                            div().flex().flex_col().items_center().gap(px(6.)).pt(px(4.))
                                .child(qr)
                                .child(div().text_size(px(11.)).text_color(theme::text_faint()).child(SharedString::from(format!("{} · {where_}", if away { "Cloudflare tunnel" } else { host.as_str() }))))
                                .child(
                                    div().id("remote-reset").px(px(8.)).h(px(20.)).flex().items_center().rounded(px(6.)).cursor_pointer()
                                        .hover(|s| s.bg(theme::menu_hover()))
                                        .text_size(px(11.)).text_color(theme::text_dim())
                                        .on_click(act(&d, Action::RemoteReset))
                                        .child("Unpair all phones"),
                                ),
                        );
                    }
                    body = body
                        .child(menu_sep())
                        .child(link_row(("set-keys", 0), "command", "Keyboard Shortcuts", Action::ToggleMenu(Menu::Keys), &d))
                        .child(link_row(("set-disk", 0), "hard-drive", "Free Up Disk Space", Action::FixStorage, &d))
                        .child(menu_sep());
                    if !v.wa_paired {
                        let built_in = whatsapp::wacli().is_some();
                        let up = whatsapp::service_up();
                        let _ = (built_in, up);
                        body = body.child(setting_row(
                            "message",
                            "WhatsApp",
                            "",
                            pill_button("wa-pair", if v.wa_qr.is_some() { "New code" } else { "Connect" }, act(&d, Action::WaPair)),
                        ));
                        if let Some((w, dark)) = v.wa_qr.clone() {
                            body = body.child(div().flex().justify_center().pt(px(4.)).pb(px(2.)).child(qr_canvas(w, dark)));
                        }
                    } else {
                        body = body.child(setting_row("message", "WhatsApp", "", pill_button("wa-forget", "Disconnect", act(&d, Action::WaForget))));
                    }
                    if let Some((note, err)) = &v.wa_note {
                        body = body.child(div().h(px(20.)).px(px(42.)).flex().items_center().text_size(px(11.)).text_color(if *err { theme::rec() } else { theme::text_faint() }).child(SharedString::from(note.clone())));
                    }
                    if v.wa_paired {
                        for (i, (_, name)) in v.config.favorites.iter().enumerate() {
                            body = body.child(
                                div().id(("wa-fav", i)).group("wa-fav").mx(px(6.)).h(px(36.)).px(px(10.)).flex().items_center().gap(px(10.)).rounded(px(9.))
                                    .hover(|s| s.bg(theme::menu_hover()))
                                    .child(avatar(name, 24., false))
                                    .child(div().flex_1().text_size(px(13.)).child(SharedString::from(name.clone())))
                                    .child(step_button(["wa-rm0", "wa-rm1", "wa-rm2", "wa-rm3", "wa-rm4", "wa-rm5", "wa-rm6", "wa-rm7"][i.min(7)], "x", act(&d, Action::WaRemove(i))).opacity(0.).group_hover("wa-fav", |s| s.opacity(1.))),
                            );
                        }
                        match &v.wa_query {
                            None => {
                                body = body.child(
                                    div().id("wa-add").mx(px(6.)).h(px(34.)).px(px(10.)).flex().items_center().gap(px(10.)).rounded(px(9.)).cursor_pointer()
                                        .hover(|s| s.bg(theme::menu_hover()))
                                        .on_click(act(&d, Action::WaSearch))
                                        .child(div().size(px(24.)).rounded_full().border_1().border_color(theme::hairline()).flex().items_center().justify_center().child(icon("plus", ICON_SM, theme::text_dim())))
                                        .child(div().text_size(px(13.)).text_color(theme::text_dim()).child("Add favorite")),
                                );
                            }
                            Some(q) => {
                                body = body.child(
                                    div().mx(px(10.)).h(px(30.)).px(px(10.)).flex().items_center().gap(px(8.)).rounded(px(8.))
                                        .bg(gpui::hsla(0., 0., 1., 0.05)).border_1().border_color(theme::drop_border())
                                        .child(icon("search", ICON, theme::text_faint()))
                                        .child(field_text_sel(q, "Search a chat or contact", true, 12.8, v.edit_fresh)),
                                );
                                body = body.child(div().h(px(4.)));
                                for (i, c) in v.wa_results.iter().take(6).enumerate() {
                                    body = body.child(
                                        div().id(("wa-res", i)).mx(px(6.)).h(px(34.)).px(px(10.)).flex().items_center().gap(px(10.)).rounded(px(9.)).cursor_pointer()
                                            .hover(|s| s.bg(theme::menu_hover()))
                                            .when(i == 0, |s| s.bg(theme::menu_selected()))
                                            .on_click(act(&d, Action::WaAdd(i)))
                                            .child(avatar(&c.name, 22., false))
                                            .child(div().flex_1().text_size(px(12.8)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(c.name.clone()))),
                                    );
                                }
                            }
                        }
                    }
                }
                Menu::Accounts(a) => {
                    let ag = &AGENTS[a];
                    body = body.child(menu_head(&format!("{} · which account?", ag.name)));
                    let bots = bot_indices(v.accounts.iter().map(|c| if c.email.is_empty() { c.folder.as_str() } else { c.email.as_str() }));
                    for (i, acc) in v.accounts.iter().enumerate() {
                        let who = if acc.email.is_empty() { acc.folder.clone() } else { acc.email.clone() };
                        body = body.child(
                            div()
                                .id(("acct", i))
                                .mx(px(6.))
                                .h(px(ACCOUNT_H))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .rounded(px(9.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::menu_hover()))
                                .on_click(act(&d, Action::AgentAs(a, i)))
                                .child(bot_avatar(bots[i], 28.))
                                .child(
                                    div().flex_1().min_w_0().flex().flex_col()
                                        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(who)))
                                        .child(div().text_size(px(11.)).text_color(theme::text_faint()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(
                                            if acc.email.is_empty() { "Not logged in yet".to_string() } else { acc.folder.clone() },
                                        ))),
                                ),
                        );
                    }
                    body = body.child(menu_sep()).child(menu_row(("acct-add", 0), &Item { label: "Add account…".into(), icon: "plus", color: theme::icon(), hint: None, action: Action::AddAccount(a) }, false, ROW_H, &d));
                }
                Menu::Groups => {
                    // Safari's tab-group menu: a check on the one you're in, plain names, actions under a line.
                    let cur = v.cur_ws();
                    for (i, w) in v.workspaces.iter().enumerate() {
                        let ids = w.order();
                        let Some(&first) = ids.first() else { continue };
                        let name = w.label.clone().unwrap_or_else(|| short(&w.path));
                        let label = name.to_string();
                        let here = cur == Some(i);
                        body = body.child(
                            check_row(("grp", i), "", here, None, Action::Focus(first), &d).relative()
                                .child(div().absolute().left(px(34.)).top_0().bottom_0().right(px(12.)).flex().items_center().gap(px(8.))
                                    .child(icon(ws_icon(w), 14., if here { theme::text() } else { theme::text_dim() }))
                                    .child(div().flex_1().min_w_0().text_size(px(13.5)).when(here, |d| d.font_weight(FontWeight::MEDIUM)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(SharedString::from(label)))),
                        );
                    }
                    // This workspace's icon (what the toolbar shows), Mac-style swatches.
                    let mine = cur.map(|i| ws_icon(&v.workspaces[i]).to_string()).unwrap_or_default();
                    let mut grid = div().px(px(12.)).pb(px(4.)).flex().flex_wrap().gap(px(2.));
                    for (k, ic) in WS_ICONS.iter().enumerate() {
                        let sel = *ic == mine;
                        grid = grid.child(
                            div().id(("ws-ic", k)).size(px(32.)).flex().items_center().justify_center().rounded(px(8.)).cursor_pointer()
                                .when(sel, |d| d.bg(theme::accent().opacity(0.22)))
                                .when(!sel, |d| d.hover(|s| s.bg(theme::menu_hover())))
                                .on_click(act(&d, Action::WsIcon(k)))
                                .child(icon(ic, 16., if sel { theme::accent() } else { theme::text_dim() })),
                        );
                    }
                    body = body
                        .child(menu_sep())
                        .child(menu_head("Icon"))
                        .child(grid)
                        .child(menu_sep())
                        .child(check_row(("grp-ren", 0), "Rename Workspace…", false, None, Action::RenameWs, &d))
                        .child(check_row(("grp-new", 0), "New Workspace", false, Some("⌘N"), Action::NewWorkspace, &d));
                }
                Menu::Issues => {
                    let all = issues::load();
                    let open: Vec<(usize, &issues::Issue)> = all.iter().enumerate().filter(|(_, i)| !i.done).collect();
                    body = body.child(menu_head("Achou um problema? Escreve aqui"));
                    body = body.child(
                        div()
                            .mx(px(12.))
                            .h(px(74.))
                            .p(px(10.))
                            .rounded(px(12.))
                            .bg(theme::wash(0.07))
                            .border_1()
                            .border_color(theme::accent().opacity(0.55))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(field_text_sel(&v.issue_buf, "ex.: no canvas não dá pra apagar desenho", true, 13.5, false))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_size(px(11.5)).text_color(theme::text_faint()).child("Enter salva · os agentes leem com velvet issues"))
                                    .child(
                                        div()
                                            .id("issue-save")
                                            .h(px(24.))
                                            .px(px(10.))
                                            .flex()
                                            .items_center()
                                            .rounded_full()
                                            .cursor_pointer()
                                            .bg(theme::accent())
                                            .text_color(gpui::black())
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .on_click(act(&d, Action::IssueSave))
                                            .child("Salvar"),
                                    ),
                            ),
                    );
                    body = body.child(div().h(px(10.)));
                    if open.is_empty() {
                        body = body.child(div().px(px(16.)).h(px(34.)).flex().items_center().text_size(px(12.5)).text_color(theme::text_faint()).child("Nenhum problema aberto"));
                    } else {
                        body = body.child(menu_head(&format!("Abertos · {}", open.len())));
                        for (k, (i, it)) in open.iter().rev().take(6).enumerate() {
                            body = body.child(
                                div()
                                    .id(("issue", k))
                                    .mx(px(8.))
                                    .h(px(44.))
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .rounded(px(10.))
                                    .hover(|s| s.bg(theme::menu_hover()))
                                    .child(
                                        div()
                                            .id(("issue-ok", k))
                                            .size(px(20.))
                                            .flex_none()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(theme::text_faint())
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|s| s.bg(theme::green().opacity(0.25)).border_color(theme::green()))
                                            .on_click(act(&d, Action::IssueDone(*i)))
                                            .child(icon("check", 11., theme::text_faint())),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(div().text_size(px(13.)).text_color(theme::text()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(it.text.clone()))
                                            .child(div().text_size(px(11.)).text_color(theme::text_faint()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("{} · {}", issues::ago(it.at), it.place))),
                                    ),
                            );
                        }
                    }
                }
                Menu::Downloads => {
                    let list = web::downloads();
                    body = body.child(menu_head("Downloads"));
                    if list.is_empty() {
                        body = body.child(div().px(px(16.)).h(px(DL_ROW_H)).flex().items_center().text_size(px(12.5)).text_color(theme::text_faint()).child("Nada baixado ainda"));
                    }
                    for (i, dl) in list.iter().take(8).enumerate() {
                        body = body.child(download_row(i, dl, &d));
                    }
                    body = body.child(menu_sep()).child(menu_row(("dl-clear", 0), &Item { label: "Limpar lista".into(), icon: "x", color: theme::icon(), hint: None, action: Action::ClearDownloads }, false, ROW_H, &d));
                }
                Menu::Agents => {
                    body = body.child(menu_head("Start an agent"));
                    if v.agents.is_empty() {
                        body = body.child(div().px(px(14.)).h(px(ROW_H)).flex().items_center().text_size(px(12.5)).text_color(theme::text_faint()).child("No agent CLI installed"));
                    }
                    for (i, &a) in v.agents.iter().enumerate() {
                        body = body.child(menu_row(("agents", i), &Velvet::agent_item(a), false, ROW_H, &d));
                    }
                }
                Menu::Sounds(ask) => {
                    let cur = if ask { &v.config.sound_ask } else { &v.config.sound_done };
                    body = body.child(back_head(if ask { "Alert Sound" } else { "Done Sound" }, &d));
                    for (i, name) in std::iter::once("None").chain(alert::sounds()).enumerate() {
                        let on = cur.as_str() == name;
                        body = body.child(
                            div().id(("snd", i)).mx(px(8.)).h(px(ROW_H)).px(px(12.)).flex().items_center().gap(px(12.)).rounded(px(9.)).cursor_pointer()
                                .when(on, |s| s.bg(theme::menu_selected()))
                                .when(!on, |s| s.hover(|s| s.bg(theme::menu_hover())))
                                .on_click(act(&d, Action::Sound(ask, name)))
                                .child(icon(if name == "None" { "volume-x" } else { "volume" }, ICON, if on { theme::text() } else { theme::icon() }))
                                .child(div().flex_1().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(name))
                                .when(on, |s| s.child(icon("check", ICON_SM, theme::text()))),
                        );
                    }
                }
                Menu::Keys => {
                    body = body.child(back_head("Keyboard Shortcuts", &d));
                    for (i, b) in keys::BINDS.iter().enumerate() {
                        let on = v.rebinding == Some(i);
                        let text: SharedString = if on { "Press keys…  ⌫ clears · Esc cancels".into() } else { keys::pretty(&keys::combo(i)).into() };
                        body = body.child(
                            div().id(("key-row", i)).mx(px(6.)).h(px(ROW_H)).px(px(10.)).flex().items_center().gap(px(10.)).rounded(px(9.)).cursor_pointer()
                                .hover(|s| s.bg(theme::menu_hover()))
                                .when(on, |s| s.bg(theme::menu_selected()))
                                .on_click(act(&d, Action::Rebind(i)))
                                .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap().overflow_hidden().text_ellipsis().child(b.label))
                                .child(
                                    div().h(px(21.)).px(px(8.)).flex().items_center().rounded(px(6.)).bg(gpui::hsla(0., 0., 1., 0.08))
                                        .text_size(px(11.8)).text_color(if on { theme::accent() } else { theme::text_dim() })
                                        .child(text),
                                ),
                        );
                    }
                    body = body.child(menu_sep()).child(menu_row(("key-reset", 0), &Item { label: "Restore defaults".into(), icon: "refresh", color: theme::icon(), hint: None, action: Action::ResetBinds }, false, ROW_H, &d));
                }
                Menu::None | Menu::Channel => {}
            }
            let dir = v.menu_dir;
            let body: gpui::AnyElement = if dir != 0.0 {
                body.pb(px(4.))
                    .relative()
                    .with_animation(
                        SharedString::from(format!("menu-page-{}", v.menu_seq)),
                        gpui::Animation::new(std::time::Duration::from_millis(260)).with_easing(|t: f32| 1.0 - (1.0 - t).powi(4)),
                        move |el, t| el.left(px(dir * 36.0 * (1.0 - t))).opacity(0.25 + 0.75 * t),
                    )
                    .into_any_element()
            } else {
                body.pb(px(4.)).into_any_element()
            };
            root.rounded(px(MENU_R)).bg(theme::menu_tint()).overflow_hidden()
                .child(div().id("menu-scroll").size_full().overflow_y_scroll().child(body))
                .into_any_element()
        }
    }
}


#[cfg(test)]
mod tests {
    #[test]
    fn same_folder_same_bytes() {
        // However it's typed (accents combined or apart), it ends up spelled like the disk.
        let h = super::home();
        let Some(real) = std::fs::read_dir(&h).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().starts_with(&*h.join("Programa").to_string_lossy())) else { return };
        assert_eq!(super::canon(h.join("Programação")), super::canon(real.clone()));
        assert_eq!(super::canon(h.join("Programação")), real);
        assert_eq!(super::canon(real.join("nao-existe-ainda")).parent().unwrap(), real);
    }

    #[test]
    fn which_agents_are_connected() {
        for (i, a) in super::AGENTS.iter().enumerate() {
            println!("{} installed={} connected={}", a.cmd, super::installed(a.cmd), super::connected(i));
        }
    }
}

/// Where macOS saves screenshots: the one set in Screenshot options, else the desktop.
fn screenshot_dir() -> PathBuf {
    thread_local!(static DIR: PathBuf = {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        std::process::Command::new("defaults")
            .args(["read", "com.apple.screencapture", "location"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| if let Some(r) = s.strip_prefix("~/") { home.join(r) } else { PathBuf::from(s) })
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| home.join("Desktop"))
    });
    DIR.with(|d| d.clone())
}

/// Working: the agent's colour, breathing. Done and waiting for you: a solid yellow dot.
fn status_mark(s: &Session, t: f32) -> Option<gpui::AnyElement> {
    if s.attention {
        return Some(div().size(px(7.)).flex_none().rounded_full().bg(theme::attention()).into_any_element());
    }
    if s.was_busy {
        let c: Hsla = s.agent.map(|a| gpui::rgba(AGENTS[a].color).into()).unwrap_or(theme::green());
        let k = 0.55 + 0.45 * (t * 4.0).sin().abs();
        return Some(div().size(px(7.)).flex_none().rounded_full().bg(c.opacity(k)).into_any_element());
    }
    None
}

/// A QR code on a white card with a quiet zone.
fn qr_canvas(w: usize, dark: Vec<bool>) -> impl IntoElement {
    canvas(|_, _, _| {}, move |b, _, window, _| {
        window.paint_quad(gpui::fill(b, gpui::white()).corner_radii(px(12.)));
        let n = w as f32 + 4.0;
        let m = (f32::from(b.size.width) / n).floor();
        let off = (f32::from(b.size.width) - m * w as f32) / 2.0;
        for (i, &dk) in dark.iter().enumerate() {
            if dk {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                window.paint_quad(gpui::fill(Bounds::new(point(b.origin.x + px(off + x * m), b.origin.y + px(off + y * m)), gpui::size(px(m), px(m))), gpui::black()));
            }
        }
    })
    .size(px(QR_BOX))
}

/// What the palette can do beyond its fixed list, worked out from the text.
#[derive(Clone)]
pub(crate) enum Smart {
    /// Start walking through an action.
    Start(FlowKind),
    /// Picked whom: (id, name).
    To(String, String),
    /// Add this picture (None: ask for files).
    FlowAdd(Option<PathBuf>),
    FlowSend,
    /// Put this in the search field and keep going ("manda pro dany ").
    Fill(String),
    Post(String, String),
    NewChan(String),
    WaText(String, String, String),
    WaFiles(String, String, Vec<PathBuf>),
    WaPick(String, String),
    /// To your phone (None: ask which files).
    Phone(Option<PathBuf>),
    /// Nothing matched: type it into the active pane (a command, or a message to its agent).
    Type(String),
}

/// Lowercase without accents, so "configuração" finds "configuracao".
fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ã' | 'â' | 'ä' => 'a',
            'é' | 'ê' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'õ' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Portuguese (and other) words for the fixed commands.
fn aliases(label: &str) -> &'static str {
    match label {
        "New terminal" => "novo terminal abrir terminal nova aba shell",
        "Free up disk space (Mole)" => "limpar disco espaco armazenamento storage liberar mac cheio",
        "Split right" => "dividir direita lado split dividir tela",
        "Split down" => "dividir baixo embaixo split",
        "Talk (Whisper)" => "falar voz microfone ditar audio",
        "Send image or file…" => "enviar arquivo imagem anexar mandar arquivo",
        "Show / hide images" => "mostrar esconder imagens prints",
        "Arrange panes in a grid" => "grade organizar arrumar",
        "Rename terminal" => "renomear nome mudar nome",
        "Float terminal" => "flutuar solto janela",
        "Zoom terminal" => "zoom maximizar ampliar",
        "New workspace" => "novo projeto workspace pasta",
        "Browser" => "navegador site abrir site",
        "Editor" => "editor codigo",
        "Remote hosts…" => "servidor ssh remoto",
        "Project templates…" => "modelos template",
        "Toggle sidebar" => "barra lateral esconder mostrar",
        "Next terminal" => "proximo seguinte",
        "Previous terminal" => "anterior voltar",
        "Copy terminal output" => "copiar saida",
        "Clear terminal" => "limpar",
        "Close terminal" => "fechar terminal fechar aba",
        "Toggle full screen" => "tela cheia",
        "Settings…" => "configuracoes ajustes preferencias opcoes",
        "Keyboard shortcuts…" => "atalhos teclado",
        "Add project…" => "adicionar projeto pasta",
        "New channel" => "novo canal criar canal grupo equipe",
        "Connect WhatsApp…" => "conectar whatsapp zap",
        "Send WhatsApp message…" => "mandar mensagem enviar mensagem whatsapp zap wpp",
        "Send photo or file on WhatsApp…" => "mandar foto enviar arquivo imagem print whatsapp zap wpp",
        "Message a channel…" => "mandar mensagem canal postar equipe grupo",
        "Tabs on top" | "Tabs in the sidebar" => "abas horizontal vertical",
        _ => "",
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum FlowKind {
    Wa,
    WaFile,
    Chan,
}

#[derive(Clone, Debug)]
pub(crate) struct Flow {
    kind: FlowKind,
    /// (id, name) once picked.
    to: Option<(String, String)>,
    files: Vec<PathBuf>,
}

/// The tokens in front of the palette's field: the action, then whom, then attachments.
fn flow_chips(v: &Velvet) -> Vec<gpui::AnyElement> {
    let Some(f) = &v.flow else { return vec![icon("search", ICON, theme::text_dim()).into_any_element()] };
    let chip = |ic: &'static str, color: Hsla, label: String| {
        div().flex_none().h(px(28.)).px(px(10.)).flex().items_center().gap(px(6.)).rounded(px(8.))
            .bg(gpui::hsla(0., 0., 1., 0.10)).border_1().border_color(gpui::hsla(0., 0., 1., 0.10))
            .child(icon(ic, ICON_SM, color))
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap().child(SharedString::from(label)))
            .into_any_element()
    };
    let (ic, color, what) = match f.kind {
        FlowKind::Wa => ("message", theme::green(), "WhatsApp"),
        FlowKind::WaFile => ("paperclip", theme::green(), "WhatsApp"),
        FlowKind::Chan => ("hash", theme::blue(), "Channel"),
    };
    let mut v = vec![chip(ic, color, what.to_string())];
    if let Some((_, name)) = &f.to {
        let short: String = name.chars().take(22).collect();
        v.push(chip(if f.kind == FlowKind::Chan { "hash" } else { "at-sign" }, theme::text_dim(), short));
    }
    for p in f.files.iter().take(3) {
        v.push(
            div().flex_none().size(px(28.)).rounded(px(6.)).overflow_hidden().border_1().border_color(gpui::hsla(0., 0., 1., 0.14))
                .child(if is_image(p) { gpui::img(p.clone()).size_full().object_fit(ObjectFit::Cover).into_any_element() } else { div().size_full().flex().items_center().justify_center().child(icon("file", ICON_SM, theme::text_dim())).into_any_element() })
                .into_any_element(),
        );
    }
    v
}

fn flow_placeholder(v: &Velvet) -> &'static str {
    match &v.flow {
        None => "Do anything: manda pro Dany oi, #front bora, fundo branco…",
        Some(f) if f.to.is_none() => if f.kind == FlowKind::Chan { "Which channel?" } else { "To whom? Type a name…" },
        Some(_) => "Message (optional)… ↩ sends",
    }
}

/// What the canvas's right-click menu does.
#[derive(Clone)]
enum BoardCmd {
    NewAgent,
    NewTerm,
    NewWeb,
    Note,
    NoteNear(u64),
    Frame,
    NewChan,
    Arrange,
    Fit,
    ClearInk,
    Role(u64),
    Rename(u64),
    Uncable(u64),
    Close(u64),
    Edit(u64),
    Hue(u64),
    Open(u64),
    Remove(u64),
    /// Show or hide a kind of thing on the board ("images", "videos", "notes", "drawings").
    Toggle(&'static str),
}

/// A cable from `p0` to `p3` as points along a soft S (leaving and arriving straight:
/// down/up when `vert`, else sideways).
fn cable_points(p0: Point<Pixels>, p3: Point<Pixels>, vert: bool, n: usize) -> Vec<Point<Pixels>> {
    let (dx, dy) = (f32::from(p3.x) - f32::from(p0.x), f32::from(p3.y) - f32::from(p0.y));
    let (c1, c2) = if vert {
        let k = (dy.abs() * 0.5).max(40.0) * if dy < 0.0 { -1.0 } else { 1.0 };
        (point(p0.x, p0.y + px(k)), point(p3.x, p3.y - px(k)))
    } else {
        let k = (dx.abs() * 0.5).max(40.0) * if dx < 0.0 { -1.0 } else { 1.0 };
        (point(p0.x + px(k), p0.y), point(p3.x - px(k), p3.y))
    };
    let bez = |a: Pixels, b: Pixels, c: Pixels, d: Pixels, t: f32| {
        let u = 1.0 - t;
        px(u * u * u * f32::from(a) + 3.0 * u * u * t * f32::from(b) + 3.0 * u * t * t * f32::from(c) + t * t * t * f32::from(d))
    };
    (0..=n).map(|i| {
        let t = i as f32 / n as f32;
        point(bez(p0.x, c1.x, c2.x, p3.x, t), bez(p0.y, c1.y, c2.y, p3.y, t))
    }).collect()
}
