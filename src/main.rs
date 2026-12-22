//! `donat` CLI: one-shot downloads, interactive REPL, login windows, profile feeds, MCP server.

use anyhow::{Result, anyhow};
use clap::{Parser, Subcommand};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use donat::model::MediaInfo;
use donat::platform::{self, ALL, Platform};
use donat::store::{self, Config};
use donat::util::human_bytes;
use donat::{cookies, download, mcp, profiles};

#[derive(Parser, Debug)]
#[command(name = "donat", version, about = "Donat: download media from 20 platforms.")]
struct Cli {
    /// URLs to download (none = interactive mode)
    urls: Vec<String>,
    /// Output folder
    #[arg(short = 'o', long)]
    dir: Option<PathBuf>,
    /// Server: 1, 2, auto or cookies
    #[arg(short = 's', long)]
    server: Option<String>,
    /// Prefer audio (MP3)
    #[arg(short = 'a', long)]
    audio: bool,
    /// Merge photos into a PDF
    #[arg(short = 'p', long)]
    pdf: bool,
    /// Read the URL from the clipboard
    #[arg(short = 'c', long)]
    clip: bool,
    /// Don't ask: download the default selection
    #[arg(short = 'y', long)]
    yes: bool,
    /// Only show media info
    #[arg(short = 'i', long)]
    info: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run the MCP server on stdio (for AI agents)
    Mcp,
    /// Open a login window and save the platform's cookies
    Login { platform: String, start_url: Option<String> },
    /// Delete saved cookies for a platform
    Logout { platform: String },
    /// Import cookies (JSON export, Netscape cookies.txt or Cookie header) from a file
    ImportCookies { platform: String, file: PathBuf },
    /// List (and optionally download) a user's posts
    Profile {
        platform: String,
        username: String,
        /// Max posts
        #[arg(short = 'n', long, default_value_t = 20)]
        max: usize,
        /// Download them
        #[arg(short = 'd', long)]
        download: bool,
    },
    /// Show supported platforms
    Platforms,
}

fn plat(id: &str) -> Result<Platform> {
    Platform::from_id(id).ok_or_else(|| anyhow!("Unknown platform '{id}'. Try: {}", ALL.iter().map(|p| p.id()).collect::<Vec<_>>().join(", ")))
}

fn server_arg(s: &str) -> String {
    match s {
        "1" => "server1".into(),
        "2" => "server2".into(),
        o => o.to_string(),
    }
}

struct Session {
    cfg: Config,
    server: Option<String>,
    audio: bool,
    pdf: bool,
    yes: bool,
    info_only: bool,
    last_url: Option<String>,
}

fn print_info(info: &MediaInfo) {
    println!("\n  {} · {}", info.platform, info.server);
    println!("  {}", info.title);
    if let Some(a) = &info.author {
        println!("  by {a}");
    }
    for (i, d) in info.downloads.iter().enumerate() {
        let q = d.quality.as_deref().map(|q| format!(" · {q}")).unwrap_or_default();
        let m = if d.is_mirror { " (mirror)" } else { "" };
        println!("  [{:>2}] {}{q}{m}", i + 1, d.kind);
    }
}

fn ask(prompt: &str) -> String {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
    s.trim().to_string()
}

/// "1,3-5", "all", "" (default).
fn parse_pick(s: &str, n: usize, default: Vec<usize>) -> Vec<usize> {
    let s = s.trim().to_lowercase();
    if s.is_empty() {
        return default;
    }
    if s == "all" || s == "a" {
        return (0..n).collect();
    }
    let mut v = vec![];
    for part in s.split([',', ' ']).filter(|p| !p.is_empty()) {
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                v.extend((a.max(1)..=b.min(n)).map(|x| x - 1));
            }
        } else if let Ok(x) = part.parse::<usize>() {
            if (1..=n).contains(&x) {
                v.push(x - 1);
            }
        }
    }
    v.dedup();
    v
}

impl Session {
    fn run_url(&mut self, url: &str) -> Result<()> {
        self.last_url = Some(url.to_string());
        let p = platform::detect(url).ok_or_else(|| anyhow!("Unsupported link."))?;
        let server = self.server.clone().unwrap_or_else(|| self.cfg.server_for(p.id()));
        eprint!("  Analyzing {}…", p.name());
        let info = donat::scrapers::scrape(url, &server);
        eprint!("\r                                        \r");
        let info = info?;
        print_info(&info);
        if self.info_only {
            return Ok(());
        }
        let default = mcp::default_pick(&info, self.audio);
        let picks = if self.yes || info.downloads.len() == 1 {
            default
        } else {
            let d: Vec<String> = default.iter().map(|i| (i + 1).to_string()).collect();
            parse_pick(&ask(&format!("  Pick items (e.g. 1,3-5 / all) [{}]: ", d.join(","))), info.downloads.len(), default)
        };
        if picks.is_empty() {
            println!("  Nothing selected.");
            return Ok(());
        }
        let items: Vec<_> = picks.iter().map(|i| info.downloads[*i].clone()).collect();
        let cancel = AtomicBool::new(false);
        let total = items.len();
        let printer = std::sync::Mutex::new(());
        let res = download::download_many(&info, &items, &self.cfg, None, &cancel, &|i, p| {
            let _g = printer.lock();
            let pct = p.fraction().map(|f| format!("{:>3.0}%", f * 100.0)).unwrap_or_else(|| human_bytes(p.downloaded));
            let spd = if p.speed > 0.0 { format!(" {}/s", human_bytes(p.speed as u64)) } else { String::new() };
            eprint!("\r  [{}/{total}] {pct}{spd}        ", i + 1);
        });
        eprintln!();
        let mut saved = vec![];
        for (it, r) in items.iter().zip(res) {
            match r {
                Ok(Some(path)) => {
                    println!("  ✓ {}", path.display());
                    saved.push(path);
                }
                Ok(None) => println!("  • {} skipped (file exists)", it.display_title()),
                Err(e) => println!("  ✗ {}: {e}", it.display_title()),
            }
        }
        if self.pdf {
            let imgs: Vec<PathBuf> = saved.iter().filter(|p| donat::files::media_kind(p) == "image").cloned().collect();
            if !imgs.is_empty() {
                let out = imgs[0].with_file_name(format!("{}.pdf", download::sanitize_title(&info.title, self.cfg.clean_filename)));
                match donat::pdf::images_to_pdf(&imgs, &out) {
                    Ok(()) => println!("  ✓ PDF {}", out.display()),
                    Err(e) => println!("  ✗ PDF: {e}"),
                }
            }
        }
        Ok(())
    }

    fn repl(&mut self) {
        println!("Donat {} — paste a link, or /help.", donat::VERSION);
        loop {
            print!("donat› ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
                break; // EOF
            }
            let line = line.trim().to_string();
            if line.is_empty() {
                continue;
            }
            if !line.starts_with('/') {
                for u in donat::util::extract_urls(&line) {
                    if let Err(e) = self.run_url(&u) {
                        println!("  ✗ {e}");
                    }
                }
                continue;
            }
            let mut parts = line.splitn(2, ' ');
            let cmd = parts.next().unwrap_or("");
            let arg = parts.next().unwrap_or("").trim();
            match cmd {
                "/exit" | "/quit" | "/q" => break,
                "/help" | "/h" => println!(
                    "  /clip  /audio  /pdf  /batch <file>  /info <url>  /retry  /history [n]  /delete <n>  /open <n>  /play <n>\n  /dir [path]  /server <1|2|auto|cookies>  /ping  /stats  /platforms  /config  /reset  /clear\n  /login <platform>  /logout <platform>  /profile <platform> <user> [max]  /exit"
                ),
                "/clip" => match donat::util::clipboard_text() {
                    Some(t) => {
                        for u in donat::util::extract_urls(&t) {
                            if let Err(e) = self.run_url(&u) {
                                println!("  ✗ {e}");
                            }
                        }
                    }
                    None => println!("  ✗ clipboard is empty or unavailable"),
                },
                "/audio" => {
                    self.audio = !self.audio;
                    println!("  Audio mode {}", if self.audio { "ON" } else { "OFF" });
                }
                "/pdf" => {
                    self.pdf = !self.pdf;
                    println!("  Photos→PDF {}", if self.pdf { "ON" } else { "OFF" });
                }
                "/info" => {
                    let prev = self.info_only;
                    self.info_only = true;
                    if let Err(e) = self.run_url(arg) {
                        println!("  ✗ {e}");
                    }
                    self.info_only = prev;
                }
                "/retry" => match self.last_url.clone() {
                    Some(u) => {
                        if let Err(e) = self.run_url(&u) {
                            println!("  ✗ {e}");
                        }
                    }
                    None => println!("  Nothing to retry."),
                },
                "/batch" => match std::fs::read_to_string(arg) {
                    Ok(t) => {
                        let prev = self.yes;
                        self.yes = true;
                        for u in donat::util::extract_urls(&t) {
                            println!("→ {u}");
                            if let Err(e) = self.run_url(&u) {
                                println!("  ✗ {e}");
                            }
                        }
                        self.yes = prev;
                    }
                    Err(e) => println!("  ✗ {e}"),
                },
                "/history" => {
                    let n: usize = arg.parse().unwrap_or(15);
                    for (i, h) in store::load_history().iter().take(n).enumerate() {
                        let when = chrono::DateTime::from_timestamp_millis(h.timestamp).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
                        println!("  {:>2}. [{}] {} · {} · {}", i + 1, h.platform, h.title, human_bytes(h.size), when);
                    }
                }
                "/delete" | "/open" | "/play" => {
                    let h = store::load_history();
                    let Some(e) = arg.parse::<usize>().ok().and_then(|n| h.get(n.wrapping_sub(1))) else {
                        println!("  Use {cmd} <number from /history>");
                        continue;
                    };
                    if cmd == "/delete" {
                        let _ = std::fs::remove_file(&e.path);
                        let id = e.id.clone();
                        let _ = store::update_history(|v| v.retain(|x| x.id != id));
                        println!("  Deleted {}", e.path);
                    } else if let Err(err) = open::that(if cmd == "/open" { std::path::Path::new(&e.path).parent().unwrap_or(std::path::Path::new(".")).to_path_buf() } else { PathBuf::from(&e.path) })
                    {
                        println!("  ✗ {err}");
                    }
                }
                "/dir" => {
                    if !arg.is_empty() {
                        self.cfg.download_dir = PathBuf::from(arg);
                        let _ = self.cfg.save();
                    }
                    println!("  Download folder: {}", self.cfg.download_dir.display());
                }
                "/server" => {
                    self.server = (!arg.is_empty() && arg != "auto").then(|| server_arg(arg));
                    println!("  Server: {}", self.server.as_deref().unwrap_or("auto (per-platform setting)"));
                }
                "/ping" => {
                    let t = std::time::Instant::now();
                    match donat::http::head("https://www.google.com/generate_204").name("Ping").send() {
                        Ok(_) => println!("  Online · {} ms", t.elapsed().as_millis()),
                        Err(e) => println!("  Offline: {e}"),
                    }
                }
                "/stats" => {
                    let s = store::stats(&store::load_history());
                    println!("  {} downloads · {} · {} videos · {} audio · {} images", s.total, human_bytes(s.total_bytes), s.videos, s.audios, s.images);
                    for (p, n) in s.by_platform {
                        println!("    {p}: {n}");
                    }
                }
                "/platforms" => print_platforms(),
                "/config" => println!("{}", serde_json::to_string_pretty(&self.cfg).unwrap_or_default()),
                "/reset" => {
                    self.cfg = Config::default();
                    let _ = self.cfg.save();
                    let _ = store::reset_counters();
                    println!("  Settings reset.");
                }
                "/clear" => print!("\x1B[2J\x1B[H"),
                "/login" => match plat(arg) {
                    Ok(p) => login(p, None),
                    Err(e) => println!("  ✗ {e}"),
                },
                "/logout" => match plat(arg).and_then(|p| cookies::clear(p).map(|_| p)) {
                    Ok(p) => println!("  Logged out of {}", p.name()),
                    Err(e) => println!("  ✗ {e}"),
                },
                "/profile" => {
                    let a: Vec<&str> = arg.split_whitespace().collect();
                    if a.len() < 2 {
                        println!("  /profile <platform> <user> [max]");
                        continue;
                    }
                    match plat(a[0]) {
                        Ok(p) => {
                            if let Err(e) =
                                profile_cmd(&self.cfg, p, a[1], a.get(2).and_then(|n| n.parse().ok()).unwrap_or(20), self.yes || ask("  Download them? [y/N] ").eq_ignore_ascii_case("y"), self.audio)
                            {
                                println!("  ✗ {e}");
                            }
                        }
                        Err(e) => println!("  ✗ {e}"),
                    }
                }
                _ => println!("  Unknown command. /help"),
            }
        }
    }
}

fn print_platforms() {
    for p in ALL {
        let login = if cookies::logged_in(p) { " [logged in]" } else { "" };
        println!("  {:<11} {}{login}", p.name(), p.domains());
    }
}

fn login(p: Platform, start: Option<&str>) {
    println!("  A {} window opened. Log in, then close it to save cookies.", p.name());
    match donat::cookies::login(p, start) {
        Ok(n) => println!("  ✓ Saved {n} cookies for {}", p.name()),
        Err(e) => println!("  ✗ {e}"),
    }
}

fn profile_cmd(cfg: &Config, p: Platform, user: &str, max: usize, dl: bool, audio: bool) -> Result<()> {
    let mut cursor: Option<String> = None;
    let mut n = 0;
    loop {
        let page = profiles::fetch(p, user, cursor.as_deref())?;
        if n == 0 {
            let pr = &page.profile;
            println!("\n  {} @{} {}", pr.display_name, pr.username.trim_start_matches('@'), pr.followers.map(|f| format!("· {} followers", profiles::fmt_count(f))).unwrap_or_default());
        }
        for it in &page.items {
            if n >= max {
                return Ok(());
            }
            n += 1;
            println!("  {:>3}. [{}] {} {}", n, it.kind, it.title, it.stats.clone().unwrap_or_default());
            println!("       {}", it.url);
            if dl {
                match profiles::item_media(p, it, &cfg.server_for(p.id())) {
                    Ok(info) => {
                        let (ok, errs) = mcp::download_selected(&info, &mcp::default_pick(&info, audio), cfg, false);
                        ok.iter().for_each(|f| println!("       ✓ {}", f.display()));
                        errs.iter().for_each(|e| println!("       ✗ {e}"));
                    }
                    Err(e) => println!("       ✗ {e}"),
                }
            }
        }
        match page.cursor {
            Some(c) if !page.items.is_empty() => cursor = Some(c),
            _ => return Ok(()),
        }
    }
}

fn main() {
    let cli = Cli::parse();
    let mut cfg = Config::load();
    if let Some(d) = &cli.dir {
        cfg.download_dir = d.clone();
    }
    cfg.apply_net();
    let code = match cli.cmd {
        Some(Cmd::Mcp) => mcp::serve().map(|_| 0),
        Some(Cmd::Login { platform, start_url }) => plat(&platform).and_then(|p| cookies::login_here(p, start_url.as_deref())).map(|n| {
            println!("Saved {n} cookies.");
            0
        }),
        Some(Cmd::Logout { platform }) => plat(&platform).and_then(cookies::clear).map(|_| 0),
        Some(Cmd::ImportCookies { platform, file }) => (|| {
            let p = plat(&platform)?;
            let raw = std::fs::read_to_string(&file)?;
            let n = cookies::save(p, cookies::parse_import(p, &raw))?;
            println!("Imported {n} {} cookies.", p.name());
            Ok(0)
        })(),
        Some(Cmd::Profile { platform, username, max, download }) => plat(&platform).and_then(|p| profile_cmd(&cfg, p, &username, max, download, cli.audio)).map(|_| 0),
        Some(Cmd::Platforms) => {
            print_platforms();
            Ok(0)
        }
        None => {
            let mut s = Session { cfg, server: cli.server.as_deref().map(server_arg), audio: cli.audio, pdf: cli.pdf, yes: cli.yes, info_only: cli.info, last_url: None };
            let mut urls = cli.urls.clone();
            if cli.clip {
                if let Some(t) = donat::util::clipboard_text() {
                    urls.extend(donat::util::extract_urls(&t));
                }
            }
            if urls.is_empty() {
                s.repl();
                Ok(0)
            } else {
                let mut failed = 0;
                for u in urls {
                    if let Err(e) = s.run_url(&u) {
                        eprintln!("  ✗ {e}");
                        failed += 1;
                    }
                }
                Ok(if failed > 0 { 1 } else { 0 })
            }
        }
    };
    match code {
        Ok(c) => std::process::exit(c),
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
    }
}
