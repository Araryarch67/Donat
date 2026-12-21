//! WhatsApp through a Node helper (whatsapp-web.js, as in wa-scraper): log in with a QR code,
//! then save profile photos and statuses. The helper and its packages live in `~/.donat/wa`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

const SCRIPT: &str = include_str!("../assets/wa/donat-wa.js");
// Same pinned whatsapp-web.js commit as wa-scraper: WhatsApp Web changes often and releases lag.
const PACKAGE: &str = r#"{"private":true,"dependencies":{"qrcode-terminal":"^0.12.0","whatsapp-web.js":"github:pedroslopez/whatsapp-web.js#38eb45b2759450cc6fccb6a7a3f2cbc3bdb87db2"}}"#;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Phase {
    #[default]
    Off,
    Installing,
    Starting,
    Qr,
    Ready,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Story {
    pub id: String,
    pub name: String,
    pub media: u32,
    pub last: i64,
}

#[derive(Default, Clone)]
pub struct State {
    pub phase: Phase,
    pub status: String,
    pub qr: Vec<Vec<bool>>,
    pub me: String,
    /// A command is running in the helper.
    pub busy: bool,
    pub notes: Vec<String>,
    pub saved: Vec<(PathBuf, String)>,
    pub stories: Option<Vec<Story>>,
    pub done: Option<String>,
    pub error: Option<String>,
}

type Notify = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct WhatsApp {
    pub state: Arc<Mutex<State>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    child: Arc<Mutex<Option<Child>>>,
}

pub fn dir() -> PathBuf {
    crate::store::data_dir().join("wa")
}

// shortcut: mobile has no Node.js, so WhatsApp is desktop-only; a native client would be needed there.
fn find(name: &str) -> Option<PathBuf> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    return which::which(name).ok();
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = name;
        None
    }
}

fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

impl WhatsApp {
    /// Installs the helper's packages on first use, then starts it. `out` is where files go.
    pub fn start(&self, out: PathBuf, notify: Notify) {
        {
            let mut s = self.state.lock().unwrap();
            if matches!(s.phase, Phase::Installing | Phase::Starting | Phase::Qr | Phase::Ready) {
                return;
            }
            *s = State { phase: Phase::Starting, status: "Starting WhatsApp…".into(), ..Default::default() };
        }
        let (state, stdin, child) = (self.state.clone(), self.stdin.clone(), self.child.clone());
        std::thread::spawn(move || {
            if let Err(e) = run(&state, &stdin, &child, &out, &notify) {
                let mut s = state.lock().unwrap();
                s.phase = Phase::Failed;
                s.busy = false;
                s.error = Some(e);
            }
            notify();
        });
    }

    pub fn send(&self, cmd: serde_json::Value) {
        let mut s = self.state.lock().unwrap();
        if let Some(w) = self.stdin.lock().unwrap().as_mut() {
            if writeln!(w, "{cmd}").and_then(|_| w.flush()).is_ok() {
                s.busy = true;
                s.done = None;
                s.error = None;
                return;
            }
        }
        s.error = Some("WhatsApp is not running".into());
    }

    /// Closing stdin lets the helper close its browser before it exits.
    pub fn stop(&self) {
        self.stdin.lock().unwrap().take();
        if let Some(mut c) = self.child.lock().unwrap().take() {
            for _ in 0..30 {
                if c.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = c.kill();
        }
    }
}

impl Drop for WhatsApp {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Node and the helper folder with its packages (Puppeteer included), installing them the first time.
pub fn setup(installing: &dyn Fn()) -> Result<(PathBuf, PathBuf), String> {
    let node = find("node").ok_or_else(|| "WhatsApp needs Node.js 18 or newer. Install it from nodejs.org, then try again.".to_string())?;
    let dir = dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("donat-wa.js"), SCRIPT).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("package.json"), PACKAGE).map_err(|e| e.to_string())?;
    if !dir.join("node_modules/whatsapp-web.js").exists() {
        installing();
        let npm = find("npm").ok_or_else(|| "npm was not found next to Node.js".to_string())?;
        // The helper drives the installed Chrome or Edge, so Puppeteer's own browser is skipped.
        let res = hidden(Command::new(npm).args(["install", "--omit=dev", "--no-audit", "--no-fund"]).current_dir(&dir).env("PUPPETEER_SKIP_DOWNLOAD", "1")).output().map_err(|e| e.to_string())?;
        if !res.status.success() {
            let err = String::from_utf8_lossy(&res.stderr);
            return Err(format!("Installing WhatsApp support failed: {}", err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("npm error")));
        }
    }
    Ok((node, dir))
}

fn run(state: &Mutex<State>, stdin: &Mutex<Option<ChildStdin>>, child: &Mutex<Option<Child>>, out: &Path, notify: &Notify) -> Result<(), String> {
    let set = |f: &dyn Fn(&mut State)| {
        f(&mut state.lock().unwrap());
        notify();
    };
    let (node, dir) = setup(&|| {
        set(&|s| {
            s.phase = Phase::Installing;
            s.status = "Installing WhatsApp support (one time, about a minute)…".into();
        })
    })?;
    set(&|s| {
        s.phase = Phase::Starting;
        s.status = "Opening WhatsApp Web…".into();
    });
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut c = hidden(Command::new(node).arg("donat-wa.js").arg(dir.join("auth")).arg(out).current_dir(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())).spawn().map_err(|e| e.to_string())?;
    *stdin.lock().unwrap() = c.stdin.take();
    let stdout = c.stdout.take().ok_or("no helper output")?;
    *child.lock().unwrap() = Some(c);
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        apply(&mut state.lock().unwrap(), &v);
        notify();
    }
    let mut s = state.lock().unwrap();
    s.busy = false;
    if s.phase != Phase::Failed {
        s.phase = Phase::Off;
        s.status = "WhatsApp closed".into();
    }
    Ok(())
}

fn apply(s: &mut State, v: &serde_json::Value) {
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    match v["t"].as_str().unwrap_or_default() {
        "status" => s.status = text("msg"),
        "qr" => {
            s.phase = Phase::Qr;
            s.qr = v["m"].as_array().map(|rows| rows.iter().map(|r| r.as_str().unwrap_or_default().chars().map(|c| c == '1').collect()).collect()).unwrap_or_default();
        }
        "ready" => {
            s.phase = Phase::Ready;
            s.me = text("me");
            s.qr.clear();
        }
        "note" => s.notes.push(text("msg")),
        "saved" => s.saved.push((PathBuf::from(text("path")), text("label"))),
        "stories" => {
            s.busy = false;
            s.stories = v["list"].as_array().map(|l| l.iter().map(|x| Story { id: x["id"].as_str().unwrap_or_default().into(), name: x["name"].as_str().unwrap_or_default().into(), media: x["count"].as_u64().unwrap_or(0) as u32, last: x["last"].as_i64().unwrap_or(0) }).collect());
        }
        "done" => {
            s.busy = false;
            s.done = Some(text("msg"));
        }
        "error" => {
            s.busy = false;
            s.error = Some(text("msg"));
            if s.phase != Phase::Ready {
                s.phase = Phase::Failed;
            }
        }
        "logout" => {
            s.phase = Phase::Off;
            s.me.clear();
            s.status = "Logged out".into();
        }
        _ => {}
    }
}

/// WhatsApp on Android keeps statuses you have viewed as plain files in a hidden `.Statuses`
/// folder: under Android/media since WhatsApp 2.21 (Android 11 scoped storage), in the storage root
/// before that. Regular and Business, and the "dual apps" copy (user 999 on Xiaomi and others).
/// Desktop WhatsApp has no such folder, so this finds nothing there.
pub fn status_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for user in ["/storage/emulated/0", "/storage/emulated/999"] {
        for app in ["WhatsApp", "WhatsApp Business"] {
            let pkg = if app == "WhatsApp" { "com.whatsapp" } else { "com.whatsapp.w4b" };
            for root in [format!("{user}/Android/media/{pkg}/{app}"), format!("{user}/{app}")] {
                let d = Path::new(&root).join("Media/.Statuses");
                if d.is_dir() {
                    out.push(d);
                }
            }
        }
    }
    out
}

/// Photos and videos in the status folders, newest first.
pub fn status_files() -> Vec<PathBuf> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = status_folders()
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| matches!(crate::files::media_kind(p), "image" | "video"))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().map(|f| f.1).collect()
}

/// Copies status files into `out`, keeping names so a second save skips them. Returns how many were new.
pub fn save_status_files(files: &[PathBuf], out: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(out)?;
    let mut n = 0;
    for f in files {
        let Some(name) = f.file_name() else { continue };
        let dest = out.join(name);
        if !dest.exists() {
            std::fs::copy(f, &dest)?;
            n += 1;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_update_state() {
        let mut s = State::default();
        apply(&mut s, &serde_json::json!({"t":"qr","m":["101","010"]}));
        assert_eq!((s.phase, s.qr[0].clone()), (Phase::Qr, vec![true, false, true]));
        apply(&mut s, &serde_json::json!({"t":"ready","me":"Ana"}));
        assert!(s.phase == Phase::Ready && s.qr.is_empty() && s.me == "Ana");
        apply(&mut s, &serde_json::json!({"t":"stories","list":[{"id":"1@c.us","name":"Budi","count":3,"last":5}]}));
        assert_eq!(s.stories.as_ref().unwrap()[0].media, 3);
        apply(&mut s, &serde_json::json!({"t":"error","msg":"x"}));
        assert_eq!(s.phase, Phase::Ready); // errors after login keep the session
    }

    #[test]
    fn saving_statuses_skips_existing() {
        let tmp = std::env::temp_dir().join(format!("donat-wa-{}", std::process::id()));
        let (src, out) = (tmp.join("src"), tmp.join("out"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.jpg"), b"x").unwrap();
        let files = vec![src.join("a.jpg")];
        assert_eq!(save_status_files(&files, &out).unwrap(), 1);
        assert_eq!(save_status_files(&files, &out).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
