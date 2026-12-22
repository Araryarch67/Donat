//! Updates page: checks the latest GitHub release and, on desktop, swaps in the new executable.

use super::{App, Task, widgets as w};
use eframe::egui::{self, RichText, Ui};
use egui_material_icons::icons::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const REPO: &str = "Araryarch67/Donat";

#[derive(Clone)]
pub struct Release {
    pub tag: String,
    pub notes: String,
    pub page: String,
    /// This device's file: (name, download URL, size in bytes).
    pub asset: Option<(String, String, u64)>,
}

#[derive(Default)]
pub struct UpdateState {
    check: Option<Task<Result<Release, String>>>,
    pub latest: Option<Result<Release, String>>,
    install: Option<Task<Result<(), String>>>,
    progress: Arc<AtomicU64>,
    pub installed: bool,
}

impl UpdateState {
    pub fn available(&self) -> bool {
        matches!(&self.latest, Some(Ok(r)) if newer(&r.tag, crate::VERSION))
    }
    pub fn start_check(&mut self, ctx: &egui::Context) {
        if self.check.is_none() {
            self.check = Some(Task::spawn(ctx, || latest().map_err(|e| e.to_string())));
        }
    }
    /// Collects finished background work; true when a check just found a newer release.
    pub fn poll(&mut self) -> bool {
        if let Some(r) = self.check.as_ref().and_then(|t| t.take()) {
            self.check = None;
            self.latest = Some(r);
            return self.available();
        }
        false
    }
}

/// Release file built for this OS and CPU by the workflows in .github/workflows.
fn asset_name(tag: &str) -> Option<String> {
    let suffix = if cfg!(target_os = "windows") {
        "windows-x64.exe"
    } else if cfg!(target_os = "macos") {
        "macos-universal"
    } else if cfg!(target_os = "android") {
        if cfg!(target_arch = "aarch64") {
            "android-arm64.apk"
        } else if cfg!(target_arch = "arm") {
            "android-arm32.apk"
        } else {
            "android-x86_64-chromebook.apk"
        }
    } else if cfg!(target_os = "linux") {
        "linux-x64"
    } else {
        return None; // iOS installs only through sideloading tools
    };
    Some(format!("Donat-{tag}-{suffix}"))
}

/// "v1.2.10" vs "1.2.9": numeric parts compared left to right.
pub fn newer(tag: &str, current: &str) -> bool {
    let parts = |s: &str| s.trim_start_matches('v').split(['.', '-']).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(tag) > parts(current)
}

fn latest() -> anyhow::Result<Release> {
    let v = crate::http::get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .name("GitHub")
        .header("Accept", "application/vnd.github+json")
        .ua("Donat-updater")
        .json()?;
    let tag = v["tag_name"].as_str().unwrap_or_default().to_string();
    anyhow::ensure!(!tag.is_empty(), "GitHub has no release yet.");
    let want = asset_name(&tag);
    let asset = v["assets"].as_array().into_iter().flatten().find(|a| want.as_deref() == a["name"].as_str()).map(|a| {
        (a["name"].as_str().unwrap_or_default().to_string(), a["browser_download_url"].as_str().unwrap_or_default().to_string(), a["size"].as_u64().unwrap_or(0))
    });
    Ok(Release { tag, notes: v["body"].as_str().unwrap_or_default().to_string(), page: v["html_url"].as_str().unwrap_or_default().to_string(), asset })
}

/// Downloads next to the running program, then swaps the files. A running exe can be renamed on
/// Windows, Linux and macOS, so the old one moves aside and is deleted on the next start.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn install(url: &str, progress: &AtomicU64) -> anyhow::Result<()> {
    use std::io::{Read, Write};
    let exe = std::env::current_exe()?;
    let new = exe.with_extension("new");
    let mut res = crate::http::download_client()?.get(url).header("User-Agent", "Donat-updater").send()?.error_for_status()?;
    let mut out = std::fs::File::create(&new)?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = res.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        progress.fetch_add(n as u64, Ordering::Relaxed);
    }
    out.flush()?;
    drop(out);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    }
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe); // put the working program back
        return Err(e.into());
    }
    Ok(())
}

/// Starts the freshly installed program and quits this one.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn restart() {
    if let Ok(exe) = std::env::current_exe() {
        // DONAT_RESTART makes the new copy wait for this one to free the single-instance port.
        if std::process::Command::new(exe).env("DONAT_RESTART", "1").spawn().is_ok() {
            std::process::exit(0);
        }
    }
}

/// Removes the previous program left by an update (it may still be closing, so try a few times).
pub fn cleanup_old() {
    std::thread::spawn(|| {
        let Ok(old) = std::env::current_exe().map(|e| e.with_extension("old")) else { return };
        for _ in 0..20 {
            if !old.exists() || std::fs::remove_file(&old).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    if app.update.latest.is_none() {
        app.update.start_check(&ctx);
    }
    if let Some(r) = app.update.install.as_ref().and_then(|t| t.take()) {
        app.update.install = None;
        match r {
            Ok(()) => app.update.installed = true,
            Err(e) => app.toast(format!("Update failed: {e}"), true),
        }
    }

    w::card(ui, &th, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Installed").color(th.text2).size(super::TYPE_BODY));
                ui.label(RichText::new(format!("Donat {}", crate::VERSION)).family(super::medium()).size(super::TYPE_HEADING));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let checking = app.update.check.is_some();
                if checking {
                    w::loader(ui, 16.0, th.text2);
                } else if w::outlined(ui, &th, "Check again").clicked() {
                    app.update.start_check(&ctx);
                }
            });
        });
    });
    ui.add_space(16.0);

    let Some(latest) = app.update.latest.clone() else {
        ui.label(RichText::new("Checking GitHub for the latest release…").color(th.text2));
        return;
    };
    let rel = match latest {
        Ok(r) => r,
        Err(e) => {
            w::empty_state(ui, &th, "Couldn't check for updates", &e);
            return;
        }
    };
    if !newer(&rel.tag, crate::VERSION) {
        w::empty_state(ui, &th, "You're up to date", &format!("{} is the latest release.", rel.tag));
        return;
    }

    w::section(ui, &th, &format!("Donat {} is available", rel.tag));
    w::card(ui, &th, |ui| {
        if app.update.installed {
            ui.label(RichText::new("Installed. Restart Donat to use the new version.").size(super::TYPE_BODY));
            ui.add_space(8.0);
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            if w::primary_icon(ui, &th, ICON_RESTART_ALT, "Restart now").clicked() {
                restart();
            }
            return;
        }
        match &rel.asset {
            Some((name, url, size)) => {
                if app.update.install.is_some() {
                    let done = app.update.progress.load(Ordering::Relaxed);
                    let frac = if *size > 0 { done as f32 / *size as f32 } else { 0.0 };
                    ui.label(RichText::new(format!("Downloading {name}… {}%", (frac * 100.0) as u32)).size(super::TYPE_BODY));
                    ui.add(egui::ProgressBar::new(frac).desired_height(4.0));
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                } else {
                    ui.label(RichText::new(format!("{name} · {:.1} MB", *size as f64 / 1_048_576.0)).color(th.text2).size(super::TYPE_BODY));
                    ui.add_space(8.0);
                    if cfg!(any(target_os = "android", target_os = "ios")) {
                        // Android installs APKs through the system installer, which the browser hands it to.
                        if w::primary_icon(ui, &th, ICON_DOWNLOAD, "Download update").clicked() {
                            ctx.open_url(egui::OpenUrl::new_tab(url));
                        }
                        // Up to 0.1.4 each APK was signed with a throwaway key, so Android refuses to
                        // install a newer one over it. From then on every release uses the same key.
                        if cfg!(target_os = "android") && newer("0.1.5", crate::VERSION) {
                            ui.add_space(8.0);
                            ui.add(egui::Label::new(RichText::new("If Android says the app was not installed, uninstall Donat once and install the downloaded file. Older versions were signed with a different key; updates after this one install normally.").size(12.5).color(th.text2)).wrap());
                        }
                    } else if w::primary_icon(ui, &th, ICON_SYSTEM_UPDATE_ALT, "Download and install").clicked() {
                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
                        {
                            app.update.progress.store(0, Ordering::Relaxed);
                            let (url, progress) = (url.clone(), app.update.progress.clone());
                            app.update.install = Some(Task::spawn(&ctx, move || install(&url, &progress).map_err(|e| e.to_string())));
                        }
                    }
                }
            }
            None => {
                ui.label(RichText::new("This release has no build for this device yet.").color(th.text2).size(super::TYPE_BODY));
                ui.add_space(8.0);
                if w::outlined(ui, &th, "Open release page").clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(&rel.page));
                }
            }
        }
    });
    if !rel.notes.trim().is_empty() {
        w::section(ui, &th, "What's new");
        w::card(ui, &th, |ui| {
            ui.label(RichText::new(rel.notes.trim()).size(super::TYPE_BODY));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order() {
        assert!(newer("v0.1.1", "0.1.0"));
        assert!(newer("v0.10.0", "0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("v0.0.9", "0.1.0"));
    }

    #[test]
    #[ignore = "network"]
    fn finds_this_platform_asset() {
        let r = latest().unwrap();
        assert!(r.asset.is_some(), "no asset named {:?} in {}", asset_name(&r.tag), r.tag);
    }
}
