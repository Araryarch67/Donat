//! Login window: opens the platform's sign-in page in a system WebView (WebView2 on
//! Windows), and when the user closes the window or presses "Save", copies the
//! platform's cookies (HttpOnly included) into the Donat cookie jar.
//!
//! Runs its own event loop, so the GUI/CLI start it as a child process:
//! `donat login <platform>`.

use anyhow::{Result, anyhow};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder};

use crate::cookies::{self, Cookie};
use crate::platform::Platform;

/// Collected from the page title bar so the user knows what to do.
const HINT: &str = "Log in, then close this window to save cookies";

/// `start` overrides the login page (e.g. a SharePoint share link on the user's tenant).
pub fn run(p: Platform, start: Option<&str>) -> Result<usize> {
    let event_loop = EventLoopBuilder::<()>::with_user_event().build();
    let window = WindowBuilder::new().with_title(format!("Donat · {} login — {HINT}", p.name())).with_inner_size(tao::dpi::LogicalSize::new(480.0, 780.0)).build(&event_loop)?;
    // One shared profile so each platform's login survives between runs.
    let mut ctx = WebContext::new(Some(crate::store::data_dir().join("webview")));
    let webview = WebViewBuilder::new_with_web_context(&mut ctx).with_url(start.unwrap_or(cookies::login_url(p)))
        // "Continue with Google/Apple/Facebook" opens a popup; WebView2's own popup keeps the opener link it needs.
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Allow)
        .build(&window)?;

    let mut saved: Option<Result<usize>> = None;
    event_loop.run_return_compat(|event, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            saved = Some(collect(&webview, p));
            *control_flow = ControlFlow::Exit;
        }
    });
    saved.unwrap_or_else(|| Err(anyhow!("Login window closed before cookies were read.")))
}

fn collect(webview: &wry::WebView, p: Platform) -> Result<usize> {
    let mut all: Vec<Cookie> = vec![];
    for c in webview.cookies()? {
        let Some(domain) = c.domain().map(String::from) else {
            continue;
        };
        let ck = Cookie { name: c.name().into(), value: c.value().into(), domain };
        if !all.iter().any(|x| x.name == ck.name && x.domain == ck.domain) {
            all.push(ck);
        }
    }
    all.retain(|c| cookies::domains(p).iter().any(|d| c.domain.trim_start_matches('.').ends_with(d)));
    if all.is_empty() {
        return Err(anyhow!("No {} cookies found. Did the login finish?", p.name()));
    }
    cookies::save(p, all)
}

/// Starts the login window as a child process and waits for it; returns the saved count.
pub fn spawn_and_wait(p: Platform, start: Option<&str>) -> Result<usize> {
    // Both donat and donat-gui understand `login <platform>`, so the running program starts itself.
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(["login", p.id()]);
    if let Some(s) = start {
        cmd.arg(s);
    }
    let st = cmd.status()?;
    cookies::reload();
    if !st.success() {
        return Err(anyhow!("No {} session was saved. Sign in fully before closing the login window.", p.name()));
    }
    Ok(cookies::count(p))
}

// tao's `run` never returns; `run_return` is the desktop variant that does.
trait RunReturnCompat {
    fn run_return_compat<F: FnMut(Event<'_, ()>, &mut ControlFlow)>(self, f: F);
}
impl RunReturnCompat for tao::event_loop::EventLoop<()> {
    fn run_return_compat<F: FnMut(Event<'_, ()>, &mut ControlFlow)>(mut self, mut f: F) {
        use tao::platform::run_return::EventLoopExtRunReturn;
        self.run_return(|e, _, cf| f(e, cf));
    }
}
