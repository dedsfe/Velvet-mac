//! `velvet drive …`: manda vídeos pro Google Drive (via rclone), confere que chegaram inteiros e
//! só então apaga do computador. Várias contas, igual ao cloud: cada conta é um remote do rclone.
//! Roda direto no terminal (não precisa do app), então funciona até com o Velvet fechado.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const VIDEO: &[&str] = &["mp4", "mov", "mkv", "webm", "m4v", "avi", "mxf", "prores"];
const AJUDA: &str = "velvet drive — sobe vídeos pro Google Drive e apaga do computador depois de conferir

  velvet drive <arquivo|pasta>…     sobe, confere (tamanho + hash) e apaga daqui
  velvet drive videos [pasta] -y    acha TODOS os vídeos da pasta (padrão: a atual) e faz o mesmo
                                    (sem -y só lista o que subiria)
  velvet drive contas               lista as contas (a marcada com * é a padrão)
  velvet drive usar <conta>         escolhe a conta padrão
  velvet drive login <nome>         conecta uma conta nova do Google (abre o navegador)
  velvet drive onde                 mostra o que já tem na pasta Velvet do Drive
  velvet drive buscar <nome>        acha um arquivo no Drive (mostra o caminho)
  velvet drive baixar <caminho> [pasta]   puxa do Drive pra cá (arquivo ou pasta)

  velvet manda <arquivo|pasta>… [pra ana]       manda o ORIGINAL (100% da qualidade) pra alguém:
                                    sobe pro Drive, confere o hash, gera o link e manda no Zap
                                    (o arquivo fica aqui também). Sem o pra, vai pro primeiro contato.
  velvet manda contatos             quem dá pra mandar (~/.config/velvet/contatos: nome = número)

opções:  --conta <nome>   usa outra conta só nessa vez
         --pasta <destino> pasta no Drive (padrão: Velvet/<nome da pasta atual>)
         --manter          sobe e confere, mas não apaga daqui
";

fn cfg_padrao() -> PathBuf {
    dirs_home().join(".config/velvet/drive-conta")
}
fn dirs_home() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/"))
}

fn rclone() -> Option<String> {
    for p in ["/opt/homebrew/bin/rclone", "/usr/local/bin/rclone", "/usr/bin/rclone"] {
        if Path::new(p).exists() {
            return Some(p.to_string());
        }
    }
    Command::new("rclone").arg("version").stdout(Stdio::null()).stderr(Stdio::null()).status().ok().filter(|s| s.success()).map(|_| "rclone".into())
}

/// contas = remotes do rclone do tipo "drive"
fn contas(rc: &str) -> Vec<String> {
    let out = Command::new(rc).args(["config", "dump"]).output();
    let Ok(out) = out else { return vec![] };
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let mut c: Vec<String> = v.as_object().map(|m| m.iter().filter(|(_, x)| x["type"] == "drive").map(|(k, _)| k.clone()).collect()).unwrap_or_default();
    c.sort();
    c
}

fn padrao(rc: &str) -> Option<String> {
    let cs = contas(rc);
    let salvo = std::fs::read_to_string(cfg_padrao()).ok().map(|s| s.trim().to_string()).filter(|s| cs.contains(s));
    salvo.or_else(|| cs.first().cloned())
}

fn e_video(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).map(|e| VIDEO.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

fn acha_videos(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let nome = e.file_name().to_string_lossy().to_string();
        if nome.starts_with('.') || matches!(nome.as_str(), "node_modules" | "target" | "Library" | ".git") {
            continue;
        }
        if p.is_dir() {
            acha_videos(&p, out);
        } else if e_video(&p) {
            out.push(p);
        }
    }
}

fn tamanho(p: &Path) -> u64 {
    if p.is_dir() {
        let mut t = 0;
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                t += tamanho(&e.path());
            }
        }
        t
    } else {
        std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
    }
}

fn humano(b: u64) -> String {
    let (v, u) = if b >= 1 << 30 { (b as f64 / (1u64 << 30) as f64, "GB") } else if b >= 1 << 20 { (b as f64 / (1u64 << 20) as f64, "MB") } else { (b as f64 / 1024.0, "KB") };
    format!("{v:.1} {u}")
}

/// sobe um arquivo/pasta, confere e (se pedir) apaga. Devolve true se deu tudo certo.
fn sobe(rc: &str, conta: &str, destino: &str, item: &Path, apagar: bool) -> bool {
    let nome = item.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let alvo = format!("{conta}:{destino}/{nome}");
    eprintln!("↑ {nome} ({}) → {alvo}", humano(tamanho(item)));
    let (verbo, conf) = if item.is_dir() { ("copy", vec!["check", "--one-way"]) } else { ("copyto", vec!["check", "--one-way"]) };
    use std::io::IsTerminal;
    let mut c = Command::new(rc);
    c.args([verbo, "--log-level", "ERROR"]);
    if std::io::stderr().is_terminal() { c.args(["--progress", "--stats-one-line"]); }
    let ok = c.arg(item).arg(&alvo).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        eprintln!("  ✗ falhou ao subir, nada foi apagado");
        return false;
    }
    // conferência: arquivo único compara pela pasta pai filtrando o nome; pasta compara inteira
    let conferido = if item.is_dir() {
        Command::new(rc).args(&conf).args(["--log-level", "ERROR"]).arg(item).arg(&alvo).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    } else {
        let pai = item.parent().unwrap_or(Path::new("."));
        Command::new(rc).args(&conf).args(["--log-level", "ERROR"]).arg("--include").arg(format!("/{}", glob_escape(&nome))).arg(pai).arg(format!("{conta}:{destino}")).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    };
    if !conferido {
        eprintln!("  ✗ subiu, mas a conferência não bateu; mantive o arquivo aqui");
        return false;
    }
    if apagar {
        let r = if item.is_dir() { std::fs::remove_dir_all(item) } else { std::fs::remove_file(item) };
        match r {
            Ok(_) => eprintln!("  ✓ no Drive e conferido, apagado daqui"),
            Err(e) => eprintln!("  ✓ no Drive e conferido, mas não consegui apagar daqui: {e}"),
        }
    } else {
        eprintln!("  ✓ no Drive e conferido (mantido aqui)");
    }
    true
}

fn glob_escape(s: &str) -> String {
    s.chars().flat_map(|c| if "*?[]{}\\".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

pub fn run(args: &[String]) -> i32 {
    let Some(rc) = rclone() else {
        eprintln!("velvet drive: precisa do rclone (brew install rclone)");
        return 1;
    };
    let mut conta: Option<String> = None;
    let mut destino: Option<String> = None;
    let mut manter = false;
    let mut sim = false;
    let mut resto: Vec<String> = vec![];
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--conta" if i + 1 < args.len() => { conta = Some(args[i + 1].clone()); i += 1; }
            "--pasta" if i + 1 < args.len() => { destino = Some(args[i + 1].trim_matches('/').to_string()); i += 1; }
            "--manter" => manter = true,
            "-y" | "--sim" => sim = true,
            "-h" | "--help" | "help" | "ajuda" => { print!("{AJUDA}"); return 0; }
            a => resto.push(a.to_string()),
        }
        i += 1;
    }
    let sub = resto.first().cloned().unwrap_or_default();
    match sub.as_str() {
        "" => { print!("{AJUDA}"); return 0; }
        "contas" => {
            let p = padrao(&rc);
            let cs = contas(&rc);
            if cs.is_empty() { println!("nenhuma conta ainda: velvet drive login <nome>"); }
            for c in cs {
                let marca = if Some(&c) == p.as_ref() { "*" } else { " " };
                let quem = Command::new(&rc).args(["about", &format!("{c}:"), "--json", "--log-level", "ERROR"]).stderr(Stdio::null()).output().ok()
                    .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
                    .map(|v| format!("{} livres", humano(v["free"].as_u64().unwrap_or(0)))).unwrap_or_else(|| "sem acesso (refaça o login)".into());
                println!("{marca} {c}  ({quem})");
            }
            return 0;
        }
        "usar" => {
            let Some(c) = resto.get(1) else { eprintln!("velvet drive usar <conta>"); return 2; };
            if !contas(&rc).contains(c) { eprintln!("velvet drive: não conheço a conta '{c}' (velvet drive contas)"); return 1; }
            let _ = std::fs::create_dir_all(cfg_padrao().parent().unwrap());
            let _ = std::fs::write(cfg_padrao(), c);
            println!("conta padrão agora é {c}");
            return 0;
        }
        "login" => {
            let Some(n) = resto.get(1) else { eprintln!("velvet drive login <nome>   (ex.: velvet drive login trabalho)"); return 2; };
            if !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') { eprintln!("nome só com letras, números, - e _"); return 2; }
            println!("abrindo o navegador pra você entrar na conta do Google…");
            let ok = Command::new(&rc).args(["config", "create", n, "drive", "scope=drive"]).status().map(|s| s.success()).unwrap_or(false);
            if ok { println!("conta '{n}' conectada. Pra deixar ela padrão: velvet drive usar {n}"); return 0; }
            eprintln!("velvet drive: o login não terminou");
            return 1;
        }
        _ => {}
    }
    let Some(conta) = conta.or_else(|| padrao(&rc)) else {
        eprintln!("velvet drive: nenhuma conta conectada ainda: velvet drive login <nome>");
        return 1;
    };
    let aqui = std::env::current_dir().unwrap_or_default();
    let projeto = aqui.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "geral".into());
    let destino = destino.unwrap_or_else(|| format!("Velvet/{projeto}"));
    if sub == "buscar" || sub == "procurar" || sub == "achar" {
        let Some(q) = resto.get(1) else { eprintln!("velvet drive buscar <parte do nome>"); return 2; };
        return Command::new(&rc).args(["lsf", "-R", "--files-only", "--ignore-case", "--include", &format!("*{}*", glob_escape(q)), "--log-level", "ERROR", &format!("{conta}:Velvet")]).status().map(|s| s.code().unwrap_or(1)).unwrap_or(1);
    }
    if sub == "baixar" || sub == "puxar" || sub == "pegar" {
        let Some(de) = resto.get(1) else { eprintln!("velvet drive baixar <caminho dentro de Velvet/> [pasta aqui]   (ache o caminho com velvet drive buscar <nome>)"); return 2; };
        let de = de.trim_start_matches('/').trim_start_matches("Velvet/");
        let para = resto.get(2).map(PathBuf::from).unwrap_or_else(|| aqui.clone());
        let _ = std::fs::create_dir_all(&para);
        println!("↓ {conta}:Velvet/{de} → {}", para.display());
        let ok = Command::new(&rc).args(["copy", "--progress", "--log-level", "ERROR", &format!("{conta}:Velvet/{de}"), &para.to_string_lossy()]).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            // Uma pasta: copia ela inteira pra dentro de uma pasta com o mesmo nome.
            let nome = Path::new(de).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let dentro = para.join(&nome);
            let ok2 = Command::new(&rc).args(["copy", "--progress", "--log-level", "ERROR", &format!("{conta}:Velvet/{de}/"), &dentro.to_string_lossy()]).status().map(|s| s.success()).unwrap_or(false);
            if !ok2 { eprintln!("velvet drive: não consegui baixar Velvet/{de}"); return 1; }
            println!("✓ em {}", dentro.display());
            return 0;
        }
        let f = para.join(Path::new(de).file_name().unwrap_or_default());
        println!("✓ em {}  (pra pôr no canvas: velvet canvas add \"{}\")", f.display(), f.display());
        return 0;
    }
    if sub == "onde" {
        return Command::new(&rc).args(["lsf", "-R", "--max-depth", "2", "--log-level", "ERROR", &format!("{conta}:Velvet")]).status().map(|s| s.code().unwrap_or(1)).unwrap_or(1);
    }
    let itens: Vec<PathBuf> = if sub == "videos" {
        let base = resto.get(1).map(PathBuf::from).unwrap_or_else(|| aqui.clone());
        let mut v = vec![];
        acha_videos(&base, &mut v);
        v.sort();
        if v.is_empty() { println!("nenhum vídeo em {}", base.display()); return 0; }
        let total: u64 = v.iter().map(|p| tamanho(p)).sum();
        println!("{} vídeos ({}) → {conta}:{destino}", v.len(), humano(total));
        for p in &v { println!("  {}  ({})", p.strip_prefix(&base).unwrap_or(p).display(), humano(tamanho(p))); }
        if !sim {
            println!("\nnada foi enviado. Pra subir{} rode de novo com -y", if manter { "" } else { " e apagar daqui" });
            return 0;
        }
        v
    } else {
        resto.iter().map(PathBuf::from).collect()
    };
    let mut falhas = 0;
    for p in &itens {
        if !p.exists() { eprintln!("✗ não achei {}", p.display()); falhas += 1; continue; }
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        if !sobe(&rc, &conta, &destino, &p, !manter) { falhas += 1; }
    }
    println!("{} de {} no Drive ({conta}:{destino})", itens.len() - falhas, itens.len());
    if falhas > 0 { 1 } else { 0 }
}

// ---------------------------------------------------------------------------------------------
// velvet manda: o arquivo original vai pro Drive (bit a bit, conferido por hash), vira um link
// e o link chega no WhatsApp da pessoa. O Zap não encosta no arquivo, então nada é comprimido.

fn contatos_arq() -> PathBuf {
    dirs_home().join(".config/velvet/contatos")
}

/// nome → chat do WhatsApp, na ordem do arquivo. O primeiro é pra quem vai quando não tem "pra".
fn contatos() -> Vec<(String, String)> {
    let p = contatos_arq();
    if !p.exists() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(&p, "# nome = número com DDI (ou o chat id do WhatsApp)\n# o primeiro da lista é o padrão. Exemplo:\n# ana = 5511900000000\n");
    }
    std::fs::read_to_string(&p).unwrap_or_default().lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(n, v)| (sem_acento(n.trim()), chat_id(v.trim())))
        .filter(|(n, v)| !n.is_empty() && !v.is_empty())
        .collect()
}

fn sem_acento(s: &str) -> String {
    s.to_lowercase().chars().map(|c| match c { 'á' | 'à' | 'â' | 'ã' => 'a', 'é' | 'ê' => 'e', 'í' => 'i', 'ó' | 'ô' | 'õ' => 'o', 'ú' => 'u', 'ç' => 'c', c => c }).collect()
}

fn chat_id(v: &str) -> String {
    if v.contains('@') { return v.to_string(); }
    let n: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
    if n.len() >= 10 { format!("{n}@s.whatsapp.net") } else { String::new() }
}

/// manda um texto pelo LocalWhatsAppMCP (o mesmo que os agentes usam)
fn zap(chat: &str, texto: &str) -> Result<(), String> {
    let par = std::fs::read_to_string(dirs_home().join(".config/local-whatsapp-mcp/pairing.json")).map_err(|_| "o WhatsApp do Mac não tá pareado (LocalWhatsAppMCP)".to_string())?;
    let tok = serde_json::from_str::<serde_json::Value>(&par).ok().and_then(|v| v["access_token"].as_str().map(String::from)).ok_or("sem token do WhatsApp")?;
    let rid = format!("velvet-manda-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let corpo = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"send_text","arguments":{"chat_id":chat,"text":texto,"request_id":rid}}});
    let out = Command::new("curl").args(["-s", "-m", "30", "-X", "POST", "http://127.0.0.1:32191/mcp", "-H", "Content-Type: application/json", "-H", "Accept: application/json, text/event-stream", "-H"])
        .arg(format!("Authorization: Bearer {tok}")).arg("--data-binary").arg(corpo.to_string()).output().map_err(|e| e.to_string())?;
    let r = String::from_utf8_lossy(&out.stdout);
    if r.contains("message_id") { Ok(()) } else if r.is_empty() { Err("o WhatsApp do Mac não respondeu (o app LocalWhatsApp tá aberto?)".into()) } else { Err(r.chars().take(200).collect()) }
}

pub fn manda(args: &[String]) -> i32 {
    let Some(rc) = rclone() else { eprintln!("velvet manda: precisa do rclone (brew install rclone)"); return 1; };
    let cs = contatos();
    if args.first().map(String::as_str) == Some("contatos") {
        for (n, c) in &cs { println!("{n:<10} {}", c.trim_end_matches("@s.whatsapp.net")); }
        println!("(edite em {})", contatos_arq().display());
        return 0;
    }
    if args.is_empty() || args[0] == "-h" || args[0] == "help" || args[0] == "ajuda" {
        println!("velvet manda <arquivo|pasta>… [pra ana]   (velvet drive help pra tudo)");
        return 0;
    }
    // "pra fulano" / "para fulano" / "--pra fulano" no fim (ou em qualquer lugar)
    let mut quem = cs.first().map(|c| c.0.clone()).unwrap_or_default();
    let mut conta: Option<String> = None;
    let mut sem_zap = false;
    let mut itens: Vec<PathBuf> = vec![];
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "pra" | "para" | "--pra" | "-p" if i + 1 < args.len() => { quem = args[i + 1].clone(); i += 1; }
            "--conta" if i + 1 < args.len() => { conta = Some(args[i + 1].clone()); i += 1; }
            "--so-link" | "--link" => sem_zap = true,
            a => itens.push(PathBuf::from(a)),
        }
        i += 1;
    }
    let chat = cs.iter().find(|(n, _)| *n == sem_acento(&quem)).map(|x| x.1.clone()).or_else(|| Some(chat_id(&quem)).filter(|c| !c.is_empty()));
    let Some(chat) = chat else {
        eprintln!("velvet manda: não sei pra quem mandar ('{quem}'). Põe em {} (nome = número)", contatos_arq().display());
        return 2;
    };
    let Some(conta) = conta.or_else(|| padrao(&rc)) else { eprintln!("velvet manda: nenhuma conta do Drive: velvet drive login <nome>"); return 1; };
    let dia = Command::new("date").arg("+%Y-%m-%d").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let destino = format!("Velvet/Enviados/{dia}");
    let mut links: Vec<(String, u64, String)> = vec![];
    for p in &itens {
        if !p.exists() { eprintln!("✗ não achei {}", p.display()); continue; }
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        if !sobe(&rc, &conta, &destino, &p, false) { continue; }
        let nome = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        // link de "qualquer um com o link" (só quem receber o link abre)
        let out = Command::new(&rc).args(["link", "--log-level", "ERROR"]).arg(format!("{conta}:{destino}/{nome}")).output();
        let link = out.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|l| l.starts_with("http"));
        match link {
            Some(l) => { println!("  🔗 {l}"); links.push((nome, tamanho(&p), l)); }
            None => eprintln!("  ✗ subiu, mas não consegui gerar o link de {nome}"),
        }
    }
    if links.is_empty() { return 1; }
    if sem_zap { return 0; }
    let mut texto = String::from(if links.len() == 1 { "Te mandei um arquivo em qualidade original 👇\n" } else { "Te mandei uns arquivos em qualidade original 👇\n" });
    for (n, t, l) in &links { texto.push_str(&format!("\n{n} ({})\n{l}\n", humano(*t))); }
    texto.push_str("\nAbre o link e toca em baixar, vem igualzinho, sem perder nada.");
    match zap(&chat, &texto) {
        Ok(()) => { println!("✓ link no Zap de {quem}"); 0 }
        Err(e) => { eprintln!("✗ não consegui mandar no Zap: {e}\n  (os links acima funcionam, dá pra colar na mão)"); 1 }
    }
}
