//! Scribd documents → PDF (port of jackthesolo's scribd.py, itself adapted from
//! themrsami/scribd-downloader, MIT). Opens the public embed viewer in a headless
//! Chrome/Edge, loads every page the embed shows, strips the viewer chrome, and prints
//! the pages to one PDF. Only what Scribd's public embed renders is saved.

use anyhow::{Result, anyhow, bail};
use headless_chrome::types::PrintToPdfOptions;
use headless_chrome::{Browser, LaunchOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::download::Progress;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

pub fn doc_id(url: &str) -> Option<String> {
    cap1(re!(r"scribd\.com/(?:[a-z]{2}/)?(?:document|doc|embeds|presentation|book)/(\d+)"), url)
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let id = doc_id(url).ok_or_else(|| anyhow!("Not a Scribd document URL (scribd.com/document/<id>/...)."))?;
    let (mut title, mut thumb) = (String::new(), None);
    if let Ok(h) = crate::http::get(format!("https://www.scribd.com/document/{id}/")).ua(CHROME_DESKTOP_UA).name("Scribd").text() {
        title = cap1(re!(r#"<meta property="og:title" content="([^"]+)""#), &h).map(|t| decode_html_entities(&t)).unwrap_or_default();
        thumb = cap1(re!(r#"<meta property="og:image" content="([^"]+)""#), &h);
    }
    if title.is_empty() {
        title = url.trim_end_matches('/').rsplit('/').next().filter(|s| !s.chars().all(|c| c.is_ascii_digit())).map(|s| dec(s).replace('-', " ")).unwrap_or(format!("Scribd {id}"));
    }
    let item = MediaItem::new("PDF", format!("scribd_pdf:{id}")).ext("pdf").quality("Rendered PDF");
    Ok(MediaInfo::new(title, vec![item], url).thumb(thumb))
}

/// Chrome/Edge/Chromium on this machine (`DONAT_CHROME` overrides).
pub fn browser_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("DONAT_CHROME") {
        return Some(PathBuf::from(p));
    }
    let mut cands: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for base in ["C:\\Program Files", "C:\\Program Files (x86)"] {
            cands.push(PathBuf::from(format!("{base}\\Google\\Chrome\\Application\\chrome.exe")));
            cands.push(PathBuf::from(format!("{base}\\Microsoft\\Edge\\Application\\msedge.exe")));
            cands.push(PathBuf::from(format!("{base}\\BraveSoftware\\Brave-Browser\\Application\\brave.exe")));
        }
        if let Some(l) = dirs::data_local_dir() {
            cands.push(l.join("Google\\Chrome\\Application\\chrome.exe"));
        }
    } else if cfg!(target_os = "macos") {
        cands.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
        cands.push("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge".into());
        cands.push("/Applications/Chromium.app/Contents/MacOS/Chromium".into());
    } else {
        for n in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "brave-browser", "brave"] {
            if let Ok(p) = which::which(n) {
                cands.push(p);
            }
        }
    }
    cands.into_iter().find(|p| p.exists())
}

const HIDE_JS: &str = r#"(() => {
['[class*="cookie"] [class*="close"]','[class*="consent"] [class*="dismiss"]','button[aria-label="Close"]'].forEach(s => { try { document.querySelectorAll(s).forEach(b => b.click()); } catch (e) {} });
['[class*="cookie"]','[class*="Cookie"]','[class*="consent"]','[class*="Consent"]','[class*="gdpr"]','[id*="cookie"]','[id*="consent"]','.cc-window','#onetrust-consent-sdk','.toolbar_top','.toolbar_bottom'].forEach(s => { try { document.querySelectorAll(s).forEach(el => el.remove()); } catch (e) {} });
document.querySelectorAll('.document_scroller').forEach(el => { Object.assign(el.style, {position:'static', overflow:'visible', maxHeight:'none', height:'auto', margin:'0', padding:'0', top:'auto', bottom:'auto'}); });
return document.querySelectorAll('.outer_page').length;
})()"#;

fn load_batch_js(pages: &[usize], timeout_ms: u64) -> String {
    format!(
        r#"(async (pageNumbers, timeoutMs) => {{
const m = window.docManager;
if (!m || !m.pages) return JSON.stringify({{supported:false}});
const st = pageNumbers.map(n => ({{n, page: m.pages[n], error: null}}));
for (const s of st) {{ if (!s.page) {{ s.error = 'missing'; continue; }} try {{ if (!s.page.innerPageElem && !s.page.loadHasStarted) s.page.load(); }} catch (e) {{ s.error = String(e); }} }}
const t0 = Date.now();
while (true) {{
  let ready = 0;
  for (const s of st) {{
    if (s.error) {{ ready++; continue; }}
    const pg = s.page; if (!pg.innerPageElem) continue;
    try {{ pg.display(); if (!pg._imagesTurnedOn) pg.turnOnImages(); }} catch (e) {{ s.error = String(e); ready++; continue; }}
    if (Array.from(pg.innerPageElem.querySelectorAll('img')).every(i => i.complete)) ready++;
  }}
  if (ready === st.length || Date.now() - t0 >= timeoutMs)
    return JSON.stringify({{supported:true, failed: st.filter(s => s.error || !s.page || !s.page.innerPageElem).map(s => s.n)}});
  await new Promise(r => setTimeout(r, 50));
}}
}})({}, {timeout_ms})"#,
        serde_json::to_string(pages).unwrap()
    )
}

/// Page size of the first page, then one PDF sheet per `.outer_page`.
const PRINT_SETUP_JS: &str = r#"(() => {
const pages = Array.from(document.querySelectorAll('.outer_page'));
if (!pages.length) return '';
const r = pages[0].getBoundingClientRect();
const w = Math.ceil(r.width), h = Math.ceil(r.height);
const s = document.createElement('style');
s.textContent = '@page{size:' + w + 'px ' + h + 'px;margin:0}'
 + '@media print{html,body{margin:0!important;padding:0!important;-webkit-print-color-adjust:exact!important;print-color-adjust:exact!important}'
 + '.outer_page{position:relative!important;margin:0!important;break-after:page;page-break-after:always;overflow:hidden!important;width:' + w + 'px!important;height:' + h + 'px!important}'
 + '[class*="cookie"],[class*="consent"],.toolbar_top,.toolbar_bottom{display:none!important}}';
document.head.appendChild(s);
return JSON.stringify({w, h});
})()"#;

fn eval_str(tab: &headless_chrome::Tab, js: &str, await_promise: bool) -> Result<String> {
    let v = tab.evaluate(js, await_promise).map_err(|e| anyhow!("Scribd viewer script failed: {e}"))?;
    Ok(v.value.map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).unwrap_or_default())
}

pub fn render(id: &str, out: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Result<()> {
    let exe = browser_path().ok_or_else(|| anyhow!("Scribd export needs Google Chrome, Microsoft Edge or Chromium installed (or set DONAT_CHROME)."))?;
    let opts = LaunchOptions::default_builder().path(Some(exe)).headless(true).window_size(Some((1600, 900))).idle_browser_timeout(Duration::from_secs(600)).build().map_err(|e| anyhow!("{e}"))?;
    let browser = Browser::new(opts).map_err(|e| anyhow!("Could not start the browser: {e}"))?;
    let tab = browser.new_tab().map_err(|e| anyhow!("{e}"))?;
    tab.set_default_timeout(Duration::from_secs(120));
    tab.navigate_to(&format!("https://www.scribd.com/embeds/{id}/content")).and_then(|t| t.wait_until_navigated()).map_err(|e| anyhow!("Could not open the Scribd embed: {e}"))?;
    std::thread::sleep(Duration::from_secs(2));
    let count: usize = eval_str(&tab, HIDE_JS, false)?.parse().unwrap_or(0);
    if count == 0 {
        bail!("No document pages found (private document, or not available as an embed).");
    }
    let total = count as u64;
    for start in (1..=count).step_by(8) {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        let batch: Vec<usize> = (start..=(start + 7).min(count)).collect();
        let r = eval_str(&tab, &load_batch_js(&batch, 120_000), true)?;
        let v: serde_json::Value = serde_json::from_str(&r).unwrap_or_default();
        if v.get("supported").and_then(|s| s.as_bool()) == Some(false) {
            bail!("Scribd page loader not found (viewer changed).");
        }
        if let Some(f) = v.get("failed").and_then(|f| f.as_array()).filter(|f| !f.is_empty()) {
            bail!("Failed to load pages {:?}", f);
        }
        progress(Progress { downloaded: *batch.last().unwrap() as u64, total: Some(total), speed: 0.0, stage: 1 });
    }
    if eval_str(&tab, PRINT_SETUP_JS, false)?.is_empty() {
        bail!("No pages to print.");
    }
    // shortcut: every sheet uses the first page's size; mixed-size documents get scaled to it.
    let pdf = tab
        .print_to_pdf(Some(PrintToPdfOptions {
            print_background: Some(true),
            prefer_css_page_size: Some(true),
            margin_top: Some(0.0),
            margin_bottom: Some(0.0),
            margin_left: Some(0.0),
            margin_right: Some(0.0),
            ..Default::default()
        }))
        .map_err(|e| anyhow!("Printing to PDF failed: {e}"))?;
    if !pdf.starts_with(b"%PDF-") {
        bail!("Browser returned an invalid PDF.");
    }
    let part = out.with_extension("pdf.part");
    std::fs::write(&part, &pdf)?;
    std::fs::rename(part, out)?;
    progress(Progress { downloaded: total, total: Some(total), speed: 0.0, stage: 2 });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids() {
        assert_eq!(super::doc_id("https://www.scribd.com/document/123456/Some-Title").as_deref(), Some("123456"));
        assert_eq!(super::doc_id("https://id.scribd.com/doc/98765/x").as_deref(), Some("98765"));
        assert_eq!(super::doc_id("https://www.scribd.com/embeds/555/content").as_deref(), Some("555"));
    }
}
