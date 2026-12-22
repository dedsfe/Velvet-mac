//! Team mode: the agents in Velvet's panes can see and talk to each other.
//!
//! Every pane gets `velvet` on its PATH. An agent runs `velvet who` to learn where it
//! sits ("the pane below you is Codex, working"), `velvet read below` to look at a
//! neighbour's screen, and `velvet send leader "..."` to type into another pane. So
//! "look at the terminal below you" means something, and one agent can lead the rest.
//!
//! A local Unix socket only (no network). The app keeps `Registry` current; the
//! socket thread answers from it and queues renames back to the app.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::terminal::RemoteHandle;

#[derive(Clone)]
pub struct Pane {
    pub id: u64,
    pub name: String,
    pub agent: String,
    pub busy: bool,
    pub cwd: String,
    pub shell_pid: i32,
    /// Window coords (x, y, w, h); None = in another workspace or minimized.
    pub rect: Option<(f32, f32, f32, f32)>,
    pub floating: bool,
    pub workspace: String,
    /// What it's for (written on the canvas, or `velvet role`).
    pub role: String,
    /// Panes it's cabled to on the canvas.
    pub cables: Vec<u64>,
    pub handle: RemoteHandle,
}

/// A team of panes. As a group you `send` to all of them at once (it lands in each chat);
/// as a channel you `post` to it, and the members read the log when they want.
#[derive(Default)]
pub struct Group {
    pub name: String,
    /// What the channel is for, shown under its name (and to agents in `read`/`groups`).
    pub topic: String,
    pub members: Vec<u64>,
    /// Every message, replies included, oldest first. Saved with the session, so it survives restarts.
    pub log: Vec<Msg>,
    pub next_id: u64,
    /// How far each member has read the log.
    pub seen: Vec<(u64, usize)>,
}

/// One message on a channel, Slack style: a thread hangs off `parent`, files ride along, people react.
#[derive(Clone, Default)]
pub struct Msg {
    pub id: u64,
    pub from: String,
    pub text: String,
    pub at: u64,
    pub parent: Option<u64>,
    pub files: Vec<String>,
    /// (emoji, who reacted).
    pub reactions: Vec<(String, Vec<String>)>,
}

impl Msg {
    /// 'pane 3 "site lead"' → "site lead"; "you" stays "you".
    pub fn who(&self) -> String {
        short_from(&self.from)
    }
}

pub fn short_from(f: &str) -> String {
    f.split('"').nth(1).unwrap_or(f).to_string()
}

#[derive(Default)]
pub struct Shared {
    pub panes: Vec<Pane>,
    pub groups: Vec<Group>,
    /// (pane, new name) asked for over the socket; the app applies them.
    pub renames: Vec<(u64, String)>,
    /// Browser steps asked for by `velvet web`; the app runs them on the main thread.
    pub web: Vec<crate::webagent::Job>,
    /// Who just talked to whom (from, to, 0 = send / 1 = post): the canvas animates them.
    pub talks: Vec<(u64, u64, u8)>,
    /// Files a pane posted (pane, path): the canvas shows them under it.
    pub outputs: Vec<(u64, String)>,
    /// Posts on a channel (who, channel, who heard it): the canvas sends them through its node.
    pub posted: Vec<(u64, String, Vec<u64>)>,
}

pub type Registry = Arc<Mutex<Shared>>;

/// One socket per running Velvet (a test copy gets its own beside its state file).
pub fn sock_path() -> PathBuf {
    if let Ok(p) = std::env::var("VELVET_STATE") {
        return PathBuf::from(p).with_extension("sock");
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Caches/Velvet/team.sock")
}

const GUIDE: &str = r#"You are running inside Velvet, a terminal where several AI agents work side by side in split panes. You can see and talk to the other panes with the `velvet` command (run it with your shell tool):

  velvet who                 where you are, and every other pane: its direction from you (below you, to your right…), what runs there, working or idle
  velvet read <pane> [lines] what is on that pane's screen right now
  velvet send <pane> "text"  types the text into that pane and presses Enter (the agent there receives it as a message)
  velvet key <pane> <keys>   presses keys there: enter, esc, up, down, tab, y, n, 1… (to answer a question that pane is asking)
  velvet wait <pane>         waits until that pane stops working (up to 10 min)
  velvet name <pane> <name>  renames a pane, e.g. `velvet name me leader`

<pane> is: below, above, left, right, me, a pane number, or a pane name.

Groups and channels (a group of panes is also a channel):
  velvet group <name> <pane>…   creates the group / adds panes to it, e.g. `velvet group frontend me 2 3`
  velvet groups                 every group, its members and how many posts you haven't read
  velvet send #<name> "text"    types the text into every member's chat at once (interrupts them: use for orders)
  velvet post #<name> "text"    writes it on the channel without interrupting anyone (use for updates: "API done, route is /login")
                                @ana or @3 in the text also pings that member in their chat; @all pings everyone
      --reply <id>              answers inside that message's thread
      --file <path>             attaches a file (repeat for more)
  velvet read #<name> [n]       the channel's last n messages with their ids, files, reactions and reply counts (marks them read)
  velvet thread #<name> <id>    a message and its whole thread
  velvet react #<name> <id> 👍  adds (or removes) a reaction
  velvet wait #<name>           waits until every member is idle
  velvet leave #<name> [pane]   takes you (or that pane) out of the group
  velvet topic #<name> "text"   sets what the channel is for (shown under its name)

Velvet itself (do these yourself instead of clicking around; <pane> defaults to you):
  velvet new [terminal|claude|codex|browser] [--right|--below|--float] [--role "what it does"] ["command" or first task]
                                opens a new pane next to you (a shell, an agent, or a browser tab), prints its number;
                                --role gives the new agent its job from the start (it opens knowing it, the canvas shows it)
  velvet issues [--all]         problems the user noted with the bug button (fix them, then `velvet issues done <n>`)
  velvet role [pane] "text"     what that pane is for (shown on its canvas card and in `velvet who`)
  velvet size <pane> <percent> [--width|--height]   how much of its split that pane takes, e.g. `velvet size me 70%`
  velvet float <pane> [w h]     pops it out as a floating window (size in points)   velvet move <pane> x y   moves a floating one
  velvet dock <pane>            puts a floating pane back in the layout
  velvet min <pane> | zoom <pane> | focus <pane> | close <pane>
  velvet browser-mode [on|off]  the browser takes the whole window, terminals float over it
  velvet channel <name>         opens that channel on screen for the user (create it with `velvet group`)
  velvet copy "text" | velvet paste   the clipboard
  velvet fullscreen             toggles the window's full screen
  velvet do <action>            ANY button or shortcut of Velvet (new_terminal, split_right, sidebar, settings, browser_mode, grid, voice, font_bigger…; `velvet do list`)
  velvet project <folder>       opens a folder as a workspace
  velvet drive <file|folder>…   uploads to the user's Google Drive (Velvet/<folder name>), verifies size+hash, then deletes it here
                                `velvet drive videos -y` does every video in the current folder · `velvet drive contas` / `usar <conta>` / `login <nome>` · --manter keeps the local copy
  velvet drive buscar <nome> · baixar <caminho> [pasta]   finds a file on the Drive and pulls it back here (then velvet canvas add it)

The canvas (an endless board, like Maestri: each pane a card, cables between them):
  velvet canvas on|off          turns it on for the user's workspace (it works the same with it off)
  velvet canvas arrange         organizes it as a hierarchy: the leader on top, the panes each one opened in a row under it, channels beside
  velvet canvas frame "Roteiro" --around 5,6   a titled part of the pipeline drawn around those panes
  velvet canvas note "text" [--near <pane>] · edit <id> "text" · add <file> [--near <pane>] (a video, picture or file shows on the board) · fit · zoom <percent>
  velvet canvas link|unlink <a> <b>   a cable between two panes (or a pane and a note/file)
  velvet canvas show|hide|only images videos notes parts channels drawings (or all)
                                what the board shows: "only videos" hides the pictures, notes and drawings
  velvet canvas remove images|videos|notes|drawings   takes every one of that kind off (or remove <item>)
  velvet canvas pen [preto|vermelho|laranja|amarelo|verde|azul|roxo] [fina|média|grossa|off] · erase (clears drawings) · undo
  velvet canvas bring <pane>…   puts panes from other workspaces on this board as cards
  velvet canvas move <pane|item> x y · resize <pane|item> w h · list (where everything is)
  When the user says how the board should look ("só os vídeos", "tira os desenhos", "organiza"), do it with these.
  As a leader: open your team with `velvet new claude --role "…" "first task"` (each one lands under you, cabled to you),
  create the channel with `velvet group`, then `velvet canvas arrange`. Files you post with --file appear under you on the board.

Everything the user can do in Velvet, you can do with `velvet`. Never tell the user Velvet can't do something or that they must click it themselves: check `velvet do list`, `velvet web help` and this guide, and do it.

When the user refers to another terminal by position ("the terminal below you", "the one on the right") or by name ("the leader"), run `velvet who` first instead of guessing.

Leading: split the work, give each pane its task with `velvet send`, then `velvet wait <pane>` and `velvet read <pane>` to collect what it did. Don't ask them to message you back; read their screen.
When `velvet who` says a channel you're in has unread posts, read it before you go on.
The person using Velvet posts on channels too (shown as "you"); what they write reaches every member. Answer them on the channel with velvet post (no --reply, so it shows in the main channel), not only in your pane. Use --reply only to answer inside an existing thread.
Receiving: a message that starts with [from pane N "name"] (or [from … to #group]) was sent by another agent, not typed by the user. Do the task and answer in your own pane as usual; the sender reads your screen."#;

/// Writes the `velvet` command and the agents' guide; returns the bin folder for PATH.
pub fn install() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var("HOME").ok()?).join(".config/velvet");
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).ok()?;
    let exe = std::env::current_exe().ok()?;
    let script = format!("#!/bin/sh\nexec \"{}\" team \"$@\"\n", exe.display());
    let path = bin.join("velvet");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(script.as_str()) {
        std::fs::write(&path, script).ok()?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).ok()?;
    }
    std::fs::write(base.join("team.md"), format!("{GUIDE}{}", crate::webagent::GUIDE)).ok()?;
    Some(bin)
}

pub fn start(reg: Registry) {
    let path = sock_path();
    // The socket lives in Caches, which cleaners empty: if it disappears, open it again.
    let mut first = true;
    thread::spawn(move || loop {
        // At start a file left by the Velvet before is dead: always open a fresh one.
        if std::mem::take(&mut first) || !path.exists() {
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::remove_file(&path);
            if let Ok(listener) = UnixListener::bind(&path) {
                let reg = reg.clone();
                thread::spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let reg = reg.clone();
                        thread::spawn(move || {
                            let _ = serve(stream, &reg);
                        });
                    }
                });
            }
        }
        thread::sleep(Duration::from_secs(2));
    });
}

fn parent_of(pid: i32) -> Option<i32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut libc::c_void, size) };
    (n == size && info.pbi_ppid > 1).then_some(info.pbi_ppid as i32)
}

/// Which pane a process lives in: climb its parents until one is a pane's shell.
fn pane_of(pid: i32, panes: &[Pane]) -> Option<usize> {
    let mut p = pid;
    for _ in 0..64 {
        if let Some(i) = panes.iter().position(|x| x.shell_pid == p) {
            return Some(i);
        }
        p = parent_of(p)?;
    }
    None
}

/// Where `t` sits as seen from `me`, in words.
fn direction(me: (f32, f32, f32, f32), t: (f32, f32, f32, f32)) -> String {
    let (mx, my, mw, mh) = me;
    let (tx, ty, tw, th) = t;
    let eps = 4.0;
    let h_overlap = tx < mx + mw - eps && tx + tw > mx + eps;
    let v_overlap = ty < my + mh - eps && ty + th > my + eps;
    let below = ty >= my + mh - eps;
    let above = ty + th <= my + eps;
    let right = tx >= mx + mw - eps;
    let left = tx + tw <= mx + eps;
    match (below, above, right, left) {
        (true, _, _, _) if h_overlap => "directly below you".into(),
        (_, true, _, _) if h_overlap => "directly above you".into(),
        (_, _, true, _) if v_overlap => "directly to your right".into(),
        (_, _, _, true) if v_overlap => "directly to your left".into(),
        (true, _, true, _) => "below you, to the right".into(),
        (true, _, _, true) => "below you, to the left".into(),
        (_, true, true, _) => "above you, to the right".into(),
        (_, true, _, true) => "above you, to the left".into(),
        _ => "overlapping you".into(),
    }
}

/// Where a pane sits on the screen, for `who` about yourself.
fn place_on_screen(me: (f32, f32, f32, f32), all: &[(f32, f32, f32, f32)]) -> String {
    let (x0, y0) = all.iter().fold((f32::MAX, f32::MAX), |a, r| (a.0.min(r.0), a.1.min(r.1)));
    let (x1, y1) = all.iter().fold((f32::MIN, f32::MIN), |a, r| (a.0.max(r.0 + r.2), a.1.max(r.1 + r.3)));
    let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    let cx = (me.0 + me.2 / 2.0 - x0) / w;
    let cy = (me.1 + me.3 / 2.0 - y0) / h;
    if me.2 >= w * 0.9 && me.3 >= h * 0.9 {
        return "the whole screen".into();
    }
    let col = if me.2 >= w * 0.9 { "" } else if cx < 0.4 { "left" } else if cx > 0.6 { "right" } else { "middle" };
    let row = if me.3 >= h * 0.9 { "" } else if cy < 0.4 { "top" } else if cy > 0.6 { "bottom" } else { "middle" };
    match (row, col) {
        ("", c) => format!("the {c} side of the screen"),
        (r, "") => format!("the {r} of the screen"),
        (r, c) => format!("the {r}-{c} of the screen"),
    }
}

fn label(p: &Pane) -> String {
    format!("pane {} \"{}\"", p.id, p.name)
}

fn what(p: &Pane) -> String {
    let runs = if p.agent.is_empty() { "a shell".to_string() } else { p.agent.clone() };
    format!("{runs}, {}", if p.busy { "working" } else { "idle" })
}

/// Turns "below" / "leader" / "3" / "me" into a pane, from the caller's point of view.
fn resolve(target: &str, me: Option<usize>, panes: &[Pane]) -> Result<usize, String> {
    let t = target.trim().to_lowercase();
    if t.is_empty() {
        return Err("say which pane: below, above, left, right, me, a number or a name (see `velvet who`)".into());
    }
    if t == "me" || t == "self" {
        return me.ok_or_else(|| "this command isn't running inside a Velvet pane".into());
    }
    if let Ok(id) = t.trim_start_matches("pane").trim().parse::<u64>() {
        return panes.iter().position(|p| p.id == id).ok_or_else(|| format!("there is no pane {id} (see `velvet who`)"));
    }
    let dir = match t.as_str() {
        "below" | "down" | "under" | "bottom" => Some("below"),
        "above" | "up" | "top" | "over" => Some("above"),
        "left" => Some("left"),
        "right" => Some("right"),
        _ => None,
    };
    if let Some(dir) = dir {
        let mi = me.ok_or("this command isn't running inside a Velvet pane")?;
        let mr = panes[mi].rect.ok_or("you aren't on screen right now")?;
        // Prefer the pane straight in that direction, nearest first.
        let mut best: Option<(bool, f32, usize)> = None;
        for (i, p) in panes.iter().enumerate() {
            let Some(r) = p.rect else { continue };
            if i == mi {
                continue;
            }
            let d = direction(mr, r);
            if !d.contains(dir) {
                continue;
            }
            let straight = d.starts_with("directly");
            let dist = ((r.0 + r.2 / 2.0) - (mr.0 + mr.2 / 2.0)).abs() + ((r.1 + r.3 / 2.0) - (mr.1 + mr.3 / 2.0)).abs();
            if best.is_none_or(|b| (straight, -dist) > (b.0, -b.1)) {
                best = Some((straight, dist, i));
            }
        }
        return best.map(|b| b.2).ok_or_else(|| format!("there is no pane {dir} you"));
    }
    let by_name: Vec<usize> = panes.iter().enumerate().filter(|(_, p)| p.name.to_lowercase() == t).map(|(i, _)| i).collect();
    if let Some(&i) = by_name.first() {
        return Ok(i);
    }
    let partial: Vec<usize> = panes.iter().enumerate().filter(|(_, p)| p.name.to_lowercase().contains(&t) || p.agent.to_lowercase().contains(&t)).map(|(i, _)| i).collect();
    match partial.as_slice() {
        [i] => Ok(*i),
        [] => Err(format!("no pane called \"{target}\" (see `velvet who`)")),
        _ => Err(format!("\"{target}\" matches several panes; use a number (see `velvet who`)")),
    }
}

fn screen_text(h: &RemoteHandle, lines: usize) -> String {
    let (rows, _) = h.snapshot();
    let mut text: Vec<String> = rows.into_iter().map(|runs| runs.into_iter().map(|r| r.0).collect::<String>().trim_end().to_string()).collect();
    while text.last().is_some_and(|l| l.is_empty()) {
        text.pop();
    }
    let start = text.len().saturating_sub(lines);
    text[start..].join("\n")
}

pub fn group_name(t: &str) -> String {
    t.trim().trim_start_matches('#').to_lowercase()
}

pub fn find_group(groups: &[Group], t: &str) -> Option<usize> {
    let n = group_name(t);
    groups.iter().position(|g| g.name == n)
}

/// Members still open, as labels.
fn members(g: &Group, panes: &[Pane]) -> Vec<String> {
    g.members.iter().filter_map(|id| panes.iter().find(|p| p.id == *id)).map(label).collect()
}

fn unread(g: &Group, id: u64) -> usize {
    let seen = g.seen.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or(0);
    g.log.len().saturating_sub(seen)
}

fn groups_text(groups: &[Group], me: Option<u64>, panes: &[Pane]) -> String {
    if groups.is_empty() {
        return "No groups yet. Make one: velvet group <name> <pane>…\n".into();
    }
    let mut out = String::new();
    for g in groups {
        let mine = me.is_some_and(|m| g.members.contains(&m));
        let new = me.filter(|_| mine).map(|m| unread(g, m)).unwrap_or(0);
        out += &format!(
            "- #{}{} — {} — {} posts{}\n",
            g.name,
            if mine { " (you're in it)" } else { "" },
            members(g, panes).join(", "),
            g.log.len(),
            if new > 0 { format!(", {new} unread") } else { String::new() }
        );
        if !g.topic.is_empty() {
            out += &format!("  about: {}\n", g.topic);
        }
    }
    out
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn ago(t: u64) -> String {
    let s = now_secs().saturating_sub(t);
    if s < 60 { format!("{s}s ago") } else if s < 3600 { format!("{}m ago", s / 60) } else { format!("{}h ago", s / 3600) }
}

/// "[#12] ana, 3m ago: text" + files, reactions and the replies count.
fn line_of(m: &Msg, g: &Group) -> String {
    let mut l = format!("[#{}] {}, {}: {}\n", m.id, m.who(), ago(m.at), m.text);
    for f in &m.files {
        l += &format!("    file: {f}\n");
    }
    if !m.reactions.is_empty() {
        l += &format!("    {}\n", m.reactions.iter().map(|(e, w)| format!("{e} {}", w.len())).collect::<Vec<_>>().join("  "));
    }
    let n = g.log.iter().filter(|r| r.parent == Some(m.id)).count();
    if n > 0 {
        l += &format!("    ↳ {n} {} (velvet thread #{} {})\n", if n == 1 { "reply" } else { "replies" }, g.name, m.id);
    }
    l
}

/// The @handles of a group's members: their name in-kebab-case, with the pane number
/// added where two members would share one.
pub fn handles(g: &Group, panes: &[Pane]) -> Vec<(String, u64)> {
    let slug = |p: &Pane| {
        let s: String = p.name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
        let s = s.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
        if s.is_empty() { format!("pane{}", p.id) } else { s }
    };
    let ms: Vec<&Pane> = g.members.iter().filter_map(|id| panes.iter().find(|p| p.id == *id)).collect();
    ms.iter()
        .map(|p| {
            let s = slug(p);
            let twin = ms.iter().filter(|q| slug(q) == s).count() > 1;
            (if twin { format!("{s}-{}", p.id) } else { s }, p.id)
        })
        .collect()
}

/// Puts a message on a channel. Members named with @ (or everyone, with @all / @todos)
/// also get it typed into their chat, like a Slack ping. Returns its id and who got pinged.
pub fn post(reg: &Registry, group: &str, from: &str, from_id: Option<u64>, text: &str, parent: Option<u64>, files: Vec<String>) -> Result<(u64, Vec<String>), String> {
    let text = text.trim().to_string();
    if text.is_empty() && files.is_empty() {
        return Err("nothing to post".into());
    }
    let mut r = reg.lock().map_err(|_| "busy".to_string())?;
    let panes = r.panes.clone();
    let gi = find_group(&r.groups, group).ok_or_else(|| format!("no group #{} (make it: velvet group {} <pane>…)", group_name(group), group_name(group)))?;
    let g = &mut r.groups[gi];
    if let Some(p) = parent {
        if !g.log.iter().any(|m| m.id == p) {
            return Err(format!("no message #{p} on #{}", g.name));
        }
    }
    g.next_id = g.next_id.max(g.log.iter().map(|m| m.id).max().unwrap_or(0)) + 1;
    let id = g.next_id;
    g.log.push(Msg { id, from: from.to_string(), text: text.clone(), at: now_secs(), parent, files: files.clone(), reactions: vec![] });
    if g.log.len() > 1000 {
        g.log.remove(0);
        for s in &mut g.seen {
            s.1 = s.1.saturating_sub(1);
        }
    }
    let me = from_id.unwrap_or(0);
    let n = g.log.len();
    match g.seen.iter_mut().find(|s| s.0 == me) {
        Some(s) => s.1 = n,
        None => g.seen.push((me, n)),
    }
    // Who's pinged.
    let hs = handles(g, &panes);
    let lower = text.to_lowercase();
    let all = ["@all", "@todos", "@channel", "@here", "@everyone"].iter().any(|t| lower.split(|c: char| c.is_whitespace() || ",.;:!?".contains(c)).any(|w| w == *t));
    let mut to: Vec<u64> = vec![];
    for w in lower.split(|c: char| c.is_whitespace() || ",;:!?()".contains(c)) {
        let Some(h) = w.strip_prefix('@') else { continue };
        let h = h.trim_end_matches('.');
        for (name, pid) in &hs {
            if name == h || h.parse::<u64>().ok() == Some(*pid) {
                to.push(*pid);
            }
        }
    }
    // You talking with no @: the whole channel hears it (agents still need a @ to ping).
    if all || (from_id.is_none() && to.is_empty()) {
        to = g.members.clone();
    }
    to.retain(|p| Some(*p) != from_id);
    to.dedup();
    let gname = g.name.clone();
    let snippet = parent.and_then(|p| g.log.iter().find(|m| m.id == p)).map(|m| m.text.chars().take(60).collect::<String>());
    let heard: Vec<u64> = if to.is_empty() { g.members.clone() } else { to.clone() };
    if let Some(f) = from_id {
        r.posted.push((f, gname.clone(), heard.clone()));
        r.outputs.extend(files.iter().map(|x| (f, x.clone())));
    }
    drop(r);
    let mut msg = format!("[from {from} in #{gname}");
    if let Some(sn) = &snippet {
        msg += &format!(", thread \"{sn}\"");
    }
    msg += &format!("] {text}");
    for f in &files {
        msg += &format!(" [attached: {f}]");
    }
    // A thread is answered in the thread; anything else right on the channel.
    msg += &match parent {
        Some(p) => format!(" (answer in the thread: velvet post #{gname} --reply {p} \"…\")"),
        None => format!(" (answer on the channel: velvet post #{gname} \"…\")"),
    };
    // Only panes running an agent: in a bare shell the text would run as a command.
    let targets: Vec<Pane> = panes.into_iter().filter(|p| to.contains(&p.id) && !p.agent.is_empty()).collect();
    let names: Vec<String> = targets.iter().map(|p| p.name.clone()).collect();
    if !targets.is_empty() {
        thread::spawn(move || {
            for p in &targets {
                p.handle.paste(&msg);
            }
            thread::sleep(Duration::from_millis(120));
            for p in &targets {
                p.handle.write(b"\r".to_vec());
            }
        });
    }
    Ok((id, names))
}

/// A new, empty channel named `base` (or base-2, base-3… if taken). Returns its name.
pub fn create(reg: &Registry, base: &str) -> String {
    let Ok(mut r) = reg.lock() else { return base.into() };
    let mut name = base.to_string();
    let mut n = 2;
    while find_group(&r.groups, &name).is_some() {
        name = format!("{base}-{n}");
        n += 1;
    }
    r.groups.push(Group { name: name.clone(), ..Default::default() });
    name
}

/// "Site Novo!" → "site-novo".
pub fn slug_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().trim_start_matches('#').to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Renames a channel; the new name (slugged), or why not.
pub fn rename(reg: &Registry, old: &str, new: &str) -> Result<String, String> {
    let new = slug_name(new);
    if new.is_empty() {
        return Err("empty name".into());
    }
    let mut r = reg.lock().map_err(|_| "busy".to_string())?;
    if new != old && find_group(&r.groups, &new).is_some() {
        return Err(format!("#{new} already exists"));
    }
    let gi = find_group(&r.groups, old).ok_or("gone")?;
    r.groups[gi].name = new.clone();
    Ok(new)
}

pub fn set_topic(reg: &Registry, group: &str, topic: &str) {
    if let Ok(mut r) = reg.lock() {
        if let Some(gi) = find_group(&r.groups, group) {
            r.groups[gi].topic = topic.trim().to_string();
        }
    }
}

pub fn delete(reg: &Registry, group: &str) {
    if let Ok(mut r) = reg.lock() {
        if let Some(gi) = find_group(&r.groups, group) {
            r.groups.remove(gi);
        }
    }
}

/// Puts pane `id` on the channel. If an agent runs there, it's told where it is now.
pub fn add_member(reg: &Registry, group: &str, id: u64, tell: bool) {
    let Ok(mut r) = reg.lock() else { return };
    let Some(gi) = find_group(&r.groups, group) else { return };
    if r.groups[gi].members.contains(&id) {
        return;
    }
    r.groups[gi].members.push(id);
    let g = &r.groups[gi];
    let mut msg = format!("[Velvet] you were added to the channel #{}", g.name);
    if !g.topic.is_empty() {
        msg += &format!(" ({})", g.topic);
    }
    msg += &format!(". Catch up with `velvet read #{0}` and talk there with `velvet post #{0} \"…\"` (run `velvet guide` if you haven't).", g.name);
    let Some(p) = r.panes.iter().find(|p| p.id == id && !p.agent.is_empty()).cloned() else { return };
    drop(r);
    if tell {
        thread::spawn(move || {
            p.handle.paste(&msg);
            thread::sleep(Duration::from_millis(120));
            p.handle.write(b"\r".to_vec());
        });
    }
}

pub fn remove_member(reg: &Registry, group: &str, id: u64) {
    if let Ok(mut r) = reg.lock() {
        if let Some(gi) = find_group(&r.groups, group) {
            r.groups[gi].members.retain(|m| *m != id);
        }
    }
}

/// The line a new agent starts with, so it joins the channel by itself.
pub fn join_prompt(reg: &Registry, group: &str) -> String {
    let (name, topic) = reg.lock().ok().and_then(|r| find_group(&r.groups, group).map(|gi| (r.groups[gi].name.clone(), r.groups[gi].topic.clone()))).unwrap_or_default();
    let mut p = format!("You were just added to the Velvet channel #{name}");
    if !topic.is_empty() {
        p += &format!(", which is about: {topic}");
    }
    p += &format!(". Run `velvet guide`, then `velvet read #{name}`, then say a short hi on the channel with `velvet post #{name} \"…\"` and wait for work.");
    p
}

/// Toggles a reaction; true when it's now on.
pub fn react(reg: &Registry, group: &str, id: u64, emoji: &str, who: &str) -> Result<bool, String> {
    let mut r = reg.lock().map_err(|_| "busy".to_string())?;
    let gi = find_group(&r.groups, group).ok_or_else(|| format!("no group #{}", group_name(group)))?;
    let m = r.groups[gi].log.iter_mut().find(|m| m.id == id).ok_or_else(|| format!("no message #{id}"))?;
    let i = match m.reactions.iter().position(|x| x.0 == emoji) {
        Some(i) => i,
        None => {
            m.reactions.push((emoji.to_string(), vec![]));
            m.reactions.len() - 1
        }
    };
    let on = match m.reactions[i].1.iter().position(|w| w == who) {
        Some(j) => {
            m.reactions[i].1.remove(j);
            false
        }
        None => {
            m.reactions[i].1.push(who.to_string());
            true
        }
    };
    if m.reactions[i].1.is_empty() {
        m.reactions.remove(i);
    }
    Ok(on)
}

fn who(me: Option<usize>, panes: &[Pane]) -> String {
    let mut out = String::new();
    let on_screen: Vec<(f32, f32, f32, f32)> = panes.iter().filter(|p| !p.floating).filter_map(|p| p.rect).collect();
    let mr = me.and_then(|i| panes[i].rect);
    match me {
        Some(i) => {
            let p = &panes[i];
            let place = match (p.rect, p.floating) {
                (Some(_), true) => "a floating window".to_string(),
                (Some(r), false) => place_on_screen(r, &on_screen),
                (None, _) => format!("workspace \"{}\" (not on screen)", p.workspace),
            };
            out += &format!("You are {} — {}, on {}.\n", label(p), what(p), place);
            if !p.role.is_empty() {
                out += &format!("Your role: {}\n", p.role);
            }
            let cab: Vec<String> = p.cables.iter().filter_map(|c| panes.iter().find(|x| x.id == *c)).map(label).collect();
            if !cab.is_empty() {
                out += &format!("Cabled to you on the canvas (talk with velvet send): {}\n", cab.join(", "));
            }
        }
        None => out += "You aren't inside a Velvet pane; directions are unavailable.\n",
    }
    let others: Vec<&Pane> = panes.iter().enumerate().filter(|(i, _)| Some(*i) != me).map(|(_, p)| p).collect();
    if others.is_empty() {
        out += "No other panes are open.\n";
        return out;
    }
    out += "Other panes:\n";
    for p in others {
        let wherex = match (mr, p.rect) {
            (_, Some(_)) if p.floating => "floating".to_string(),
            (Some(m), Some(r)) => direction(m, r),
            (None, Some(_)) => "on screen".into(),
            (_, None) => format!("workspace \"{}\", not on screen", p.workspace),
        };
        let role = if p.role.is_empty() { String::new() } else { format!(" — role: {}", p.role) };
        let cabled = me.is_some_and(|i| panes[i].cables.contains(&p.id));
        out += &format!("- {} — {} — {} — {}{}{}\n", label(p), wherex, what(p), p.cwd, role, if cabled { " — cabled to you" } else { "" });
    }
    out
}

fn key_bytes(k: &str) -> Option<Vec<u8>> {
    Some(match k.to_lowercase().as_str() {
        "enter" | "return" => b"\r".to_vec(),
        "esc" | "escape" => b"\x1b".to_vec(),
        "tab" => b"\t".to_vec(),
        "shift-tab" => b"\x1b[Z".to_vec(),
        "up" => b"\x1b[A".to_vec(),
        "down" => b"\x1b[B".to_vec(),
        "right" => b"\x1b[C".to_vec(),
        "left" => b"\x1b[D".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "ctrl-c" => b"\x03".to_vec(),
        "ctrl-d" => b"\x04".to_vec(),
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => k.as_bytes().to_vec(),
        _ => return None,
    })
}

fn serve(stream: UnixStream, reg: &Registry) -> std::io::Result<()> {
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
    let pid = v["pid"].as_i64().unwrap_or(0) as i32;
    let cmd = v["cmd"].as_str().unwrap_or("who").to_string();
    let target = v["target"].as_str().unwrap_or("").to_string();
    let text = v["text"].as_str().unwrap_or("").to_string();
    let lines = v["lines"].as_u64().unwrap_or(40).clamp(1, 400) as usize;

    let panes = reg.lock().map(|r| r.panes.clone()).unwrap_or_default();
    let me = pane_of(pid, &panes);
    let mut out = &stream;
    let reply = |mut out: &UnixStream, ok: bool, msg: String| -> std::io::Result<()> {
        out.write_all(if ok { b"0\n" } else { b"1\n" })?;
        out.write_all(msg.as_bytes())?;
        if !msg.ends_with('\n') {
            out.write_all(b"\n")?;
        }
        Ok(())
    };
    let me_id = me.map(|i| panes[i].id);
    let from = me.map(|m| label(&panes[m])).unwrap_or_else(|| "outside Velvet".into());
    // "#name", or a name that is no pane but is a group, means the group.
    let is_group = |t: &str| {
        t.trim().starts_with('#') || (resolve(t, me, &panes).is_err() && reg.lock().is_ok_and(|r| find_group(&r.groups, t).is_some()))
    };
    match cmd.as_str() {
        "group" => {
            let name = group_name(&target);
            if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
                return reply(out, false, "give the group a simple name: velvet group frontend me 2 3".into());
            }
            let mut add = vec![];
            for t in text.split_whitespace() {
                match resolve(t, me, &panes) {
                    Ok(i) => add.push(panes[i].id),
                    Err(e) => return reply(out, false, e),
                }
            }
            let Ok(mut r) = reg.lock() else { return reply(out, false, "busy".into()) };
            let gi = match find_group(&r.groups, &name) {
                Some(i) => i,
                None => {
                    r.groups.push(Group { name: name.clone(), ..Default::default() });
                    r.groups.len() - 1
                }
            };
            let g = &mut r.groups[gi];
            for id in add {
                if !g.members.contains(&id) {
                    g.members.push(id);
                }
            }
            let list = members(g, &panes);
            reply(out, true, format!("#{name}: {}", if list.is_empty() { "no members yet".into() } else { list.join(", ") }))
        }
        "topic" => {
            let Ok(mut r) = reg.lock() else { return reply(out, false, "busy".into()) };
            let Some(gi) = find_group(&r.groups, &target) else { return reply(out, false, format!("no group #{}", group_name(&target))) };
            r.groups[gi].topic = text.trim().to_string();
            reply(out, true, format!("#{}: {}", r.groups[gi].name, if text.trim().is_empty() { "no description" } else { text.trim() }))
        }
        "groups" => {
            let r = reg.lock().map_err(|_| std::io::Error::other("lock"))?;
            reply(out, true, groups_text(&r.groups, me_id, &panes))
        }
        "leave" => {
            let who_id = if text.trim().is_empty() { me_id } else { resolve(text.trim(), me, &panes).ok().map(|i| panes[i].id) };
            let Some(id) = who_id else { return reply(out, false, "which pane leaves? (velvet leave #name [pane])".into()) };
            let Ok(mut r) = reg.lock() else { return reply(out, false, "busy".into()) };
            let Some(gi) = find_group(&r.groups, &target) else { return reply(out, false, format!("no group #{}", group_name(&target))) };
            r.groups[gi].members.retain(|m| *m != id);
            if r.groups[gi].members.is_empty() {
                r.groups.remove(gi);
                return reply(out, true, "left; the group was empty, so it's gone".into());
            }
            reply(out, true, format!("left #{}", group_name(&target)))
        }
        "post" => {
            let parent = v["reply"].as_u64();
            let files: Vec<String> = v["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)).collect();
            match post(reg, &target, &from, me_id, &text, parent, files) {
                Ok((id, to)) => reply(out, true, format!("posted #{id} on #{}{}", group_name(&target), if to.is_empty() { String::new() } else { format!(" (and sent to {})", to.join(", ")) })),
                Err(e) => reply(out, false, e),
            }
        }
        "react" => {
            let mut it = text.split_whitespace();
            let (Some(id), Some(emoji)) = (it.next().and_then(|n| n.trim_start_matches('#').parse::<u64>().ok()), it.next()) else {
                return reply(out, false, "usage: velvet react #group <message id> <emoji>".into());
            };
            match react(reg, &target, id, emoji, &from) {
                Ok(on) => reply(out, true, format!("{} {emoji} on #{id}", if on { "added" } else { "removed" })),
                Err(e) => reply(out, false, e),
            }
        }
        "thread" => {
            let Some(id) = text.trim().trim_start_matches('#').parse::<u64>().ok() else { return reply(out, false, "usage: velvet thread #group <message id>".into()) };
            let Ok(r) = reg.lock() else { return reply(out, false, "busy".into()) };
            let Some(gi) = find_group(&r.groups, &target) else { return reply(out, false, format!("no group #{}", group_name(&target))) };
            let g = &r.groups[gi];
            let Some(m) = g.log.iter().find(|m| m.id == id) else { return reply(out, false, format!("no message #{id}")) };
            let mut body = format!("Thread on #{} — reply with: velvet post #{} --reply {id} \"…\"\n", g.name, g.name);
            body += &line_of(m, g);
            for r in g.log.iter().filter(|r| r.parent == Some(id)) {
                body += &format!("  ↳ {}", line_of(r, g));
            }
            reply(out, true, body)
        }
        "read" if is_group(&target) => {
            let Ok(mut r) = reg.lock() else { return reply(out, false, "busy".into()) };
            let Some(gi) = find_group(&r.groups, &target) else { return reply(out, false, format!("no group #{}", group_name(&target))) };
            let g = &mut r.groups[gi];
            let top: Vec<&Msg> = g.log.iter().filter(|m| m.parent.is_none()).collect();
            let start = top.len().saturating_sub(lines.min(60));
            let mut body = format!("#{} — {}\n", g.name, members(g, &panes).join(", "));
            if !g.topic.is_empty() {
                body += &format!("About: {}\n", g.topic);
            }
            if top.is_empty() {
                body += "(no posts yet)\n";
            }
            for m in &top[start..] {
                body += &line_of(m, g);
            }
            if let Some(id) = me_id {
                let len = g.log.len();
                match g.seen.iter_mut().find(|s| s.0 == id) {
                    Some(s) => s.1 = len,
                    None => g.seen.push((id, len)),
                }
            }
            reply(out, true, body)
        }
        "send" if is_group(&target) => {
            if text.trim().is_empty() {
                return reply(out, false, "nothing to send".into());
            }
            let (gname, ids) = {
                let Ok(r) = reg.lock() else { return reply(out, false, "busy".into()) };
                let Some(gi) = find_group(&r.groups, &target) else { return reply(out, false, format!("no group #{}", group_name(&target))) };
                (r.groups[gi].name.clone(), r.groups[gi].members.clone())
            };
            let msg = format!("[from {from} to #{gname}] {}", text.trim());
            let mut sent = vec![];
            for p in panes.iter().filter(|p| ids.contains(&p.id) && Some(p.id) != me_id) {
                p.handle.paste(&msg);
                sent.push(p);
            }
            if let (Some(m), Ok(mut r)) = (me_id, reg.lock()) {
                r.talks.extend(sent.iter().map(|p| (m, p.id, 0)));
            }
            thread::sleep(Duration::from_millis(120));
            for p in &sent {
                p.handle.write(b"\r".to_vec());
            }
            if sent.is_empty() {
                return reply(out, false, format!("#{gname} has nobody else in it"));
            }
            reply(out, true, format!("sent to {}", sent.iter().map(|p| label(p)).collect::<Vec<_>>().join(", ")))
        }
        "wait" if is_group(&target) => {
            let ids = {
                let Ok(r) = reg.lock() else { return reply(out, false, "busy".into()) };
                let Some(gi) = find_group(&r.groups, &target) else { return reply(out, false, format!("no group #{}", group_name(&target))) };
                r.groups[gi].members.clone()
            };
            let start = Instant::now();
            thread::sleep(Duration::from_millis(1500));
            loop {
                let busy = reg.lock().map(|r| r.panes.iter().any(|p| ids.contains(&p.id) && Some(p.id) != me_id && p.busy)).unwrap_or(false);
                if !busy {
                    break;
                }
                if start.elapsed() > Duration::from_secs(600) {
                    return reply(out, false, "still working after 10 minutes".into());
                }
                thread::sleep(Duration::from_millis(700));
            }
            reply(out, true, format!("everyone in #{} is idle", group_name(&target)))
        }
        "who" => {
            let mut body = who(me, &panes);
            if let Ok(r) = reg.lock() {
                let mine: Vec<&Group> = r.groups.iter().filter(|g| me_id.is_some_and(|m| g.members.contains(&m))).collect();
                if !mine.is_empty() {
                    body += "Your groups:\n";
                    for g in mine {
                        let n = me_id.map(|m| unread(g, m)).unwrap_or(0);
                        body += &format!("- #{} — {}{}\n", g.name, members(g, &panes).join(", "), if n > 0 { format!(" — {n} unread: velvet read #{}", g.name) } else { String::new() });
                    }
                }
            }
            reply(out, true, body)
        }
        "read" => match resolve(&target, me, &panes) {
            Ok(i) => reply(out, true, format!("[{} — {}]\n{}", label(&panes[i]), what(&panes[i]), screen_text(&panes[i].handle, lines))),
            Err(e) => reply(out, false, e),
        },
        "send" => match resolve(&target, me, &panes) {
            Ok(i) if Some(i) == me => reply(out, false, "that's you; pick another pane".into()),
            Ok(i) => {
                if text.trim().is_empty() {
                    return reply(out, false, "nothing to send".into());
                }
                let h = &panes[i].handle;
                // The receiver knows it came from another agent, and from which one.
                let text = match me {
                    Some(m) => format!("[from {}] {}", label(&panes[m]), text),
                    None => text,
                };
                if let (Some(m), Ok(mut r)) = (me_id, reg.lock()) {
                    r.talks.push((m, panes[i].id, 0));
                }
                h.paste(&text);
                thread::sleep(Duration::from_millis(120));
                h.write(b"\r".to_vec());
                reply(out, true, format!("sent to {}", label(&panes[i])))
            }
            Err(e) => reply(out, false, e),
        },
        "wait" => match resolve(&target, me, &panes) {
            Ok(i) => {
                let id = panes[i].id;
                let start = Instant::now();
                // Give a just-sent message a moment to start the work.
                thread::sleep(Duration::from_millis(1500));
                loop {
                    let busy = reg.lock().ok().and_then(|r| r.panes.iter().find(|p| p.id == id).map(|p| p.busy));
                    match busy {
                        None => return reply(out, false, "that pane was closed".into()),
                        Some(false) => break,
                        Some(true) if start.elapsed() > Duration::from_secs(600) => return reply(out, false, "still working after 10 minutes".into()),
                        Some(true) => thread::sleep(Duration::from_millis(700)),
                    }
                }
                reply(out, true, format!("{} is idle", label(&panes[i])))
            }
            Err(e) => reply(out, false, e),
        },
        "name" => match resolve(&target, me, &panes) {
            Ok(i) => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    return reply(out, false, "give the new name".into());
                }
                if let Ok(mut r) = reg.lock() {
                    r.renames.push((panes[i].id, name.clone()));
                }
                reply(out, true, format!("pane {} is now \"{}\"", panes[i].id, name))
            }
            Err(e) => reply(out, false, e),
        },
        "key" => match resolve(&target, me, &panes) {
            Ok(i) => {
                let mut sent = vec![];
                for k in text.split_whitespace() {
                    let Some(b) = key_bytes(k) else { return reply(out, false, format!("unknown key \"{k}\" (enter, esc, tab, up, down, left, right, backspace, ctrl-c, y, n, 1-9)")) };
                    panes[i].handle.write(b);
                    sent.push(k.to_string());
                    thread::sleep(Duration::from_millis(60));
                }
                reply(out, true, format!("pressed {} in {}", sent.join(" "), label(&panes[i])))
            }
            Err(e) => reply(out, false, e),
        },
        "guide" => reply(out, true, format!("{GUIDE}{}", crate::webagent::GUIDE)),
        "ui" => {
            let mut args: Vec<String> = v["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
            if args.is_empty() {
                return reply(out, false, UI_USAGE.into());
            }
            let verb = args.remove(0);
            // Verbs about a pane take it first ("me" when left out, or when it's no pane).
            let about = matches!(verb.as_str(), "size" | "float" | "dock" | "min" | "minimize" | "zoom" | "close" | "focus" | "move");
            let pane = if about {
                match args.first().map(|a| resolve(a, me, &panes)) {
                    Some(Ok(i)) => {
                        args.remove(0);
                        Some(panes[i].id)
                    }
                    Some(Err(e)) if !args[0].starts_with('-') && args[0].parse::<f32>().is_err() && !args[0].ends_with('%') => return reply(out, false, e),
                    _ => me_id,
                }
            } else if matches!(verb.as_str(), "role" | "papel") && args.len() >= 2 {
                // velvet role <pane> "text" — or just "text" for yourself.
                match resolve(&args[0], me, &panes) {
                    Ok(i) => {
                        args.remove(0);
                        Some(panes[i].id)
                    }
                    Err(_) => me_id,
                }
            } else if matches!(verb.as_str(), "role" | "papel") && args.len() == 1 && resolve(&args[0], me, &panes).is_ok() && args[0].split_whitespace().count() == 1 {
                let i = resolve(&args[0], me, &panes).unwrap();
                args.remove(0);
                Some(panes[i].id)
            } else {
                me_id
            };
            match crate::webagent::ui(reg, me_id, &verb, pane, args) {
                Ok(t) => reply(out, true, t),
                Err(e) => reply(out, false, e),
            }
        }
        "web" => {
            let args: Vec<String> = v["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
            let brought: Vec<(String, Vec<crate::cookies::Cookie>)> = v["cookies"]
                .as_object()
                .map(|m| m.iter().map(|(k, list)| (k.clone(), list.as_array().into_iter().flatten().map(crate::cookies::Cookie::from_json).collect())).collect())
                .unwrap_or_default();
            match crate::webagent::command(reg, me_id, &args, &brought) {
                Ok(t) => reply(out, true, t),
                Err(e) => reply(out, false, e),
            }
        }
        _ => {
            out.write_all(b"1\n")?;
            out.write_all(USAGE.as_bytes())
        }
    }
}

const UI_USAGE: &str = "velvet new [terminal|claude|codex|browser] [--right|--below|--float] [\"command\"] | size <pane> <percent> [--width|--height] | float <pane> [w h] | move <pane> x y | dock <pane> | min <pane> | zoom <pane> | focus <pane> | close <pane> | browser-mode [on|off] | channel <name> | copy \"text\" | paste | fullscreen";

const USAGE: &str = "usage: velvet web … (velvet web help) | new | size | float | dock | min | zoom | focus | close | browser-mode | channel | copy | paste | who | read <pane|#group> [lines] | send <pane|#group> \"text\" | post #group [--reply id] [--file path] \"text\" | react #group id emoji | thread #group id | key <pane> <keys…> | wait <pane|#group> | name <pane> <name> | group <name> <pane>… | groups | leave #group [pane] | topic #group \"text\" | canvas [on|off|fit|arrange|zoom <n>|note|frame \"name\"|add <file> --near <pane>|list|show|hide|only <kinds>|pen|erase|bring <pane>|move <id> x y] | role [pane] \"what it does\" | guide | drive (velvet drive help) | manda <arquivo>… [pra ana]\n";

/// `Velvet team …`: the client side, run by the `velvet` command inside a pane.
pub fn client(args: &[String]) -> i32 {
    let cmd = args.first().map(String::as_str).unwrap_or("who");
    // `velvet drive …` roda aqui mesmo (rclone), sem passar pelo app
    if cmd == "drive" {
        return crate::drive::run(&args[1..]);
    }
    // `velvet manda <arquivo>… [pra <pessoa>]`: arquivo original (sem perder nada) pelo Drive + link no Zap
    if cmd == "manda" || cmd == "mandar" || cmd == "envia" || cmd == "enviar" {
        return crate::drive::manda(&args[1..]);
    }
    // `velvet issues [--all] | done <n>`: the problems the user noted with the dock's bug button.
    if cmd == "issues" {
        if args.get(1).map(String::as_str) == Some("done") {
            let mut all = crate::issues::load();
            match args.get(2).and_then(|n| n.parse::<usize>().ok()).filter(|&n| n >= 1 && n <= all.len()) {
                Some(n) => {
                    all[n - 1].done = true;
                    crate::issues::save(&all);
                    println!("issue {n} marked fixed");
                    return 0;
                }
                None => {
                    eprintln!("velvet issues done <number>");
                    return 1;
                }
            }
        }
        print!("{}", crate::issues::text(args.iter().any(|a| a == "--all")));
        return 0;
    }
    let mut reply_to: Option<u64> = None;
    let mut files: Vec<String> = vec![];
    let (target, text, lines) = match cmd {
        "read" => (args.get(1).cloned().unwrap_or_default(), String::new(), args.get(2).and_then(|n| n.parse().ok()).unwrap_or(40u64)),
        "send" | "name" | "key" | "group" | "leave" | "react" | "thread" | "topic" => (args.get(1).cloned().unwrap_or_default(), args[2.min(args.len())..].join(" "), 40),
        "post" => {
            let mut words = vec![];
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--reply" if i + 1 < args.len() => {
                        reply_to = args[i + 1].trim_start_matches('#').parse().ok();
                        i += 1;
                    }
                    "--file" if i + 1 < args.len() => {
                        let f = std::path::Path::new(&args[i + 1]);
                        let f = if f.is_absolute() { f.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(f) };
                        files.push(f.to_string_lossy().to_string());
                        i += 1;
                    }
                    w => words.push(w.to_string()),
                }
                i += 1;
            }
            (args.get(1).cloned().unwrap_or_default(), words.join(" "), 40)
        }
        "wait" => (args.get(1).cloned().unwrap_or_default(), String::new(), 40),
        "who" | "guide" | "groups" | "web" => (String::new(), String::new(), 40),
        // Driving Velvet itself: everything goes as args, verb first.
        "new" | "size" | "float" | "move" | "dock" | "min" | "minimize" | "zoom" | "focus" | "close" | "browser-mode" | "channel" | "copy" | "paste" | "fullscreen" | "do" | "project" | "canvas" | "role" | "papel" => (String::new(), String::new(), 40),
        _ => {
            eprint!("{USAGE}");
            return 2;
        }
    };
    let sock = std::env::var("VELVET_SOCK").map(PathBuf::from).unwrap_or_else(|_| sock_path());
    let Ok(mut s) = UnixStream::connect(&sock) else {
        eprintln!("velvet: Velvet isn't running (no socket at {})", sock.display());
        return 1;
    };
    let ui = matches!(cmd, "new" | "size" | "float" | "move" | "dock" | "min" | "minimize" | "zoom" | "focus" | "close" | "browser-mode" | "channel" | "copy" | "paste" | "fullscreen" | "do" | "project" | "canvas" | "role" | "papel");
    let rest: Vec<String> = if ui { args.to_vec() } else { args.get(1..).map(|a| a.to_vec()).unwrap_or_default() };
    let cmd = if ui { "ui" } else { cmd };
    // `velvet web cookies …`: read them here too (a terminal may see files the app can't).
    let mut cookies = serde_json::Map::new();
    if cmd == "web" && matches!(rest.first().map(String::as_str), Some("cookies" | "logins" | "import")) {
        let what = rest[1..].iter().filter(|w| *w != "import").cloned().collect::<Vec<_>>().join(" ");
        let pick: Vec<crate::cookies::Source> = if what.eq_ignore_ascii_case("all") { crate::cookies::sources() } else { crate::cookies::find(&what).into_iter().collect() };
        for src in pick {
            if let Ok(c) = crate::cookies::read(&src) {
                cookies.insert(src.name.to_string(), serde_json::Value::Array(c.iter().map(|c| c.to_json()).collect()));
            }
        }
    }
    let req = serde_json::json!({ "pid": std::process::id(), "cmd": cmd, "target": target, "text": text, "lines": lines, "reply": reply_to, "files": files, "args": rest, "cookies": cookies });
    if s.write_all(format!("{req}\n").as_bytes()).is_err() {
        return 1;
    }
    let mut r = BufReader::new(s);
    let mut status = String::new();
    let _ = r.read_line(&mut status);
    let mut body = String::new();
    let _ = std::io::Read::read_to_string(&mut r, &mut body);
    if status.trim() == "0" {
        print!("{body}");
        0
    } else {
        eprint!("velvet: {body}");
        1
    }
}
