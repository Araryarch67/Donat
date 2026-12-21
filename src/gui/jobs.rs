//! Download manager: batches run on background threads; the UI reads shared progress.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::download::{self, Progress};
use crate::model::{MediaInfo, MediaItem};
use crate::store::Config;

#[derive(Clone, Debug)]
pub enum Status {
    Queued,
    Running,
    Done(PathBuf),
    Skipped,
    Failed(String),
    Cancelled,
}

pub struct Job {
    pub id: u64,
    pub title: String,
    pub label: String,
    pub platform: String,
    pub thumb: Option<String>,
    pub progress: Progress,
    pub status: Status,
    pub cancel: Arc<AtomicBool>,
    pub notified: bool,
    /// Kept for retry.
    pub info: MediaInfo,
    pub item: MediaItem,
}

#[derive(Default)]
pub struct Jobs {
    pub list: Arc<Mutex<Vec<Job>>>,
    /// Photos to merge into a PDF once a batch finishes: (job indexes, output name).
    pdf_batches: Arc<Mutex<Vec<(Vec<u64>, String)>>>,
    next_id: std::sync::atomic::AtomicU64,
}

fn find(l: &mut [Job], id: u64) -> Option<&mut Job> {
    l.iter_mut().find(|j| j.id == id)
}

impl Jobs {
    pub fn active(&self) -> usize {
        self.list.lock().unwrap().iter().filter(|j| matches!(j.status, Status::Running | Status::Queued)).count()
    }

    /// Queues `items` of `info`; they download with `cfg.concurrency` workers.
    pub fn enqueue(&self, ctx: &eframe::egui::Context, info: &MediaInfo, items: Vec<MediaItem>, cfg: &Config, as_pdf: bool) {
        if items.is_empty() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let ids: Vec<u64> = items.iter().map(|_| self.next_id.fetch_add(1, Ordering::SeqCst)).collect();
        {
            let mut l = self.list.lock().unwrap();
            for (it, id) in items.iter().zip(&ids) {
                l.push(Job {
                    id: *id,
                    title: info.title.clone(),
                    label: it.display_title(),
                    platform: info.platform.clone(),
                    thumb: it.thumbnail.clone().or_else(|| info.thumbnail.clone()),
                    progress: Progress::default(),
                    status: Status::Queued,
                    cancel: cancel.clone(),
                    notified: false,
                    info: info.clone(),
                    item: it.clone(),
                });
            }
        }
        if as_pdf {
            self.pdf_batches.lock().unwrap().push((ids.clone(), download::sanitize_title(&info.title, cfg.clean_filename)));
        }
        let (list, info, cfg, ctx) = (self.list.clone(), info.clone(), cfg.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = download::download_many(&info, &items, &cfg, None, &cancel, &|i, p| {
                if let Some(j) = find(&mut list.lock().unwrap(), ids[i]) {
                    j.progress = p;
                    if matches!(j.status, Status::Queued) {
                        j.status = Status::Running;
                    }
                }
                ctx.request_repaint();
            });
            let mut l = list.lock().unwrap();
            for (i, r) in res.into_iter().enumerate() {
                if let Some(j) = find(&mut l, ids[i]) {
                    j.status = match r {
                        Ok(Some(p)) => Status::Done(p),
                        Ok(None) => Status::Skipped,
                        Err(e) if j.cancel.load(Ordering::Relaxed) || e.to_string() == "Cancelled" => Status::Cancelled,
                        Err(e) => Status::Failed(e.to_string()),
                    };
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn retry(&self, ctx: &eframe::egui::Context, id: u64, cfg: &Config) {
        let (info, item) = {
            let mut l = self.list.lock().unwrap();
            let Some(pos) = l.iter().position(|j| j.id == id && !matches!(j.status, Status::Running | Status::Queued)) else {
                return;
            };
            let j = l.remove(pos);
            (j.info, j.item)
        };
        self.enqueue(ctx, &info, vec![item], cfg, false);
    }

    pub fn clear_finished(&self) {
        self.list.lock().unwrap().retain(|j| matches!(j.status, Status::Running | Status::Queued));
    }

    /// Toasts for finished jobs and photo→PDF merges.
    /// Returns true when a download finished since the last call.
    pub fn pump(&self, toasts: &mut Vec<super::Toast>) -> bool {
        let mut saved = false;
        let mut l = self.list.lock().unwrap();
        for j in l.iter_mut().filter(|j| !j.notified) {
            let msg = match &j.status {
                Status::Done(p) => Some((format!("Saved {}", p.file_name().and_then(|f| f.to_str()).unwrap_or("")), false)),
                Status::Failed(e) => Some((format!("{}: {e}", j.label), true)),
                Status::Skipped => Some(("Skipped (file exists)".into(), false)),
                _ => None,
            };
            if let Some((text, error)) = msg {
                j.notified = true;
                saved |= matches!(j.status, Status::Done(_));
                toasts.push(super::Toast { text, error, at: std::time::Instant::now() });
            }
        }
        let mut batches = self.pdf_batches.lock().unwrap();
        batches.retain(|(idx, name)| {
            let done = idx.iter().all(|i| l.iter().find(|j| j.id == *i).is_none_or(|j| !matches!(j.status, Status::Running | Status::Queued)));
            if !done {
                return true;
            }
            let imgs: Vec<PathBuf> = idx
                .iter()
                .filter_map(|i| match l.iter().find(|j| j.id == *i).map(|j| &j.status) {
                    Some(Status::Done(p)) if crate::files::media_kind(p) == "image" => Some(p.clone()),
                    _ => None,
                })
                .collect();
            if let Some(first) = imgs.first() {
                let out = first.with_file_name(format!("{name}.pdf"));
                let r = crate::pdf::images_to_pdf(&imgs, &out);
                saved |= r.is_ok();
                toasts.push(super::Toast {
                    text: match &r {
                        Ok(()) => format!("PDF saved: {name}.pdf"),
                        Err(e) => format!("PDF: {e}"),
                    },
                    error: r.is_err(),
                    at: std::time::Instant::now(),
                });
            }
            false
        });
        saved
    }
}
