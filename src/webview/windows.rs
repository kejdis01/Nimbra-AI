//! The email's web view on Windows: WebView2 through wry, with what wry does not offer done
//! through WebView2's own API and Win32. See `super` for what every platform's view must do.
//!
//! WebView2 is a window of its own laid over the app's, so the Mac's means are matched with
//! a window's:
//! - What of the email shows (the column, short of the sidebar, around a hole for what the
//!   app draws on top) is the view window's region (`region::set`). Outside it the window is
//!   neither drawn nor clicked, so the app shows there and takes the clicks.
//! - WebView2 draws all of its view, however little of it is on screen. So the view is never
//!   taller than `TALLEST`: a taller email is shown through a view that tall, its page
//!   scrolled to the part on screen (`anchor_for`).
//! - Up and down scrolling over the email scrolls the conversation: the page hands it to the
//!   app (`PAGE_SCRIPT`, `wheel`).
//! - `dark_mail.js` is in every page from its start, and does its work only in a page that
//!   carries this view's own mark (`mark`), which no mail can know.
//! - A page is handed over as a string (`NavigateToString`), which WebView2 refuses past
//!   2 MB: a mail with a large picture in it (pictures are in the page as data URLs). One
//!   that size is served instead from the app's own address (`super::PAGE_HOST`), and if
//!   even that fails a note says so, rather than leaving the view blank.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER,
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, ICoreWebView2_12, ICoreWebView2_16,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, CapturePreviewCompletedHandler,
    FocusChangedEventHandler, ProcessFailedEventHandler, StatusBarTextChangedEventHandler,
};
use windows::Win32::Foundation::HWND;
use windows::core::{HSTRING, Interface as _};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::http::{Request, Response, header};
use wry::{Rect, WebView, WebViewBuilder, WebViewBuilderExtWindows as _, WebViewExtWindows as _};

use super::{
    Bounds, PAGE_HOST, anchor_for, dark_script, document_with, head, mark, peeked, visible_part,
};

/// What `snapshot` answers in.
pub const SNAPSHOT_FORMAT: image::ImageFormat = image::ImageFormat::Png;

/// The tallest the view is made (points): taller emails are shown through it, scrolled.
/// As tall as `mail_views` takes pictures of, so a picture is always of the whole email.
const TALLEST: f32 = 4000.;

const WHITE: wry::RGBA = (255, 255, 255, 255);

/// The page under a darkened email before it is recoloured: the app's dark surface, which
/// is what shows under a Mac's see-through view (`Theme::dark().surface`, as `dark_mail.js`).
fn dark_surface() -> wry::RGBA {
    let [r, g, b] = crate::theme::Theme::dark_surface();
    (r, g, b, 255)
}

/// The corner radius of a hole (points), as the Mac's.
const HOLE_RADIUS: f32 = 18.;

/// The app's own scheme, which wry serves on Windows at `https://nimbrapage.localhost/`
/// (`PAGE_HOST`, with `with_https_scheme`).
const PAGE_SCHEME: &str = "nimbrapage";

/// The most `NavigateToString` takes: 2 MB, which WebView2's documentation does not say
/// is counted in bytes of UTF-8 or of UTF-16, so the larger (UTF-16) is counted.
const LARGEST_STRING: usize = 2 * 1024 * 1024;

/// Whether `html` can be handed over as a string (`LARGEST_STRING`).
fn fits_as_string(html: &str) -> bool {
    html.len() <= LARGEST_STRING / 2 || html.encode_utf16().count() * 2 <= LARGEST_STRING
}

/// The page served at the app's own address: its number and its HTML. Only the page last
/// handed over is served, and only at its own path.
type Served = Arc<Mutex<Option<(u64, Arc<[u8]>)>>>;

/// What the app's own address answers `path` (`/<number>`): the page served, while it is
/// the one asked for. WebView2 caches none of it, and the mail's remote pictures are not
/// told where they were shown (no referrer).
fn serve(served: &Served, path: &str) -> Response<Cow<'static, [u8]>> {
    let page = served
        .lock()
        .ok()
        .and_then(|page| page.as_ref().map(|(n, html)| (*n, html.clone())))
        .filter(|(n, _)| path.strip_prefix('/') == Some(n.to_string().as_str()));
    let response = Response::builder()
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    match page {
        Some((_, html)) => response
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Cow::Owned(html.to_vec())),
        None => response.status(404).body(Cow::Borrowed(&[][..])),
    }
    .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

/// What the view shows when an email cannot be loaded at all.
fn too_large() -> String {
    format!(
        "<p style=\"margin:16px 0;opacity:.6\">{}</p>",
        crate::print::esc(&t!("reading-too-large"))
    )
}

/// Nimbra's script in every page, before the mail: up and down scrolling goes to the app
/// (the email is as tall as its page, so it has nothing to scroll), sideways scrolling stays
/// with the email. Only says how far; the app checks what it is told (`wheel`).
const PAGE_SCRIPT: &str = "(()=>{'use strict';const v=window.chrome&&window.chrome.webview;\
if(!v)return;const post=v.postMessage.bind(v);\
window.addEventListener('wheel',(e)=>{if(Math.abs(e.deltaY)<Math.abs(e.deltaX))return;\
e.preventDefault();post('wheel '+e.deltaY+' '+e.deltaMode);},{capture:true,passive:false});})();";

/// A scroll the page hands over (`PAGE_SCRIPT`) as wheel units, Windows' 120 a notch, as
/// the system sent it: WebView2 makes a notch `lines` × 100/3 CSS pixels at zoom 1. Up is
/// positive. `None` for anything else.
fn wheel_units(message: &str, zoom: f32, lines: u32) -> Option<i16> {
    let mut words = message.split(' ');
    if words.next() != Some("wheel") {
        return None;
    }
    let delta: f64 = words.next()?.parse().ok().filter(|d: &f64| d.is_finite())?;
    let mode: u32 = words.next()?.parse().ok()?;
    if words.next().is_some() {
        return None;
    }
    let lines = f64::from(lines.clamp(1, 100));
    let notches = match mode {
        // Pixels (CSS, so at the page's zoom), lines, pages.
        0 => delta * f64::from(zoom) / (lines * 100. / 3.),
        1 => delta / lines,
        2 => delta,
        _ => return None,
    };
    let units = (-notches * 120.).round();
    (units != 0.).then(|| units.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16)
}

/// The view window's frame and region, as last set (physical pixels).
type Applied = (Px, Option<Px>, Option<Px>);
/// Left, top, right and bottom.
type Px = (i32, i32, i32, i32);

pub struct HtmlView {
    view: WebView,
    /// Documents handed over that have not started loading (see `navigation`).
    loads: Rc<Cell<u32>>,
    /// The account of the mail shown, for the `mailto:` links in it.
    account: Rc<RefCell<Option<String>>>,
    /// Whether the keyboard is in the view (WebView2 says when it comes and goes).
    keyboard: Rc<Cell<bool>>,
    /// The zoom last applied (`set_zoom`), shared with the scroll handler.
    zoom: Rc<Cell<f32>>,
    /// This view's mark, for the pages it darkens (`mark`).
    mark: String,
    darkened: Cell<bool>,
    /// Whether the view is on screen (`set_visible`), so Ctrl+C goes to it only then.
    shown: Cell<bool>,
    /// Whether its column has put it in place (`place`). Until then it sits where wry
    /// made it, at the window's top-left corner, so it is not put on screen.
    placed: Cell<bool>,
    /// The hole cut in it, and how far from the window's left edge the app draws over it
    /// (window points), with where it was last placed (full, clip), to place it again when
    /// either changes.
    hole: Cell<Option<Bounds>>,
    left: Cell<f32>,
    last: Cell<Option<(Bounds, Bounds)>>,
    /// How far down the email its page is scrolled (points; `anchor_for`).
    anchor: Cell<f32>,
    applied: Cell<Option<Applied>>,
    /// The page served at the app's own address (`serve`), and the last one's number.
    served: Served,
    pages: Cell<u64>,
}

impl HtmlView {
    /// Creates the (hidden) web view as a child of the app window, with `loaded` called
    /// each time a page has loaded (its images too).
    pub fn with_loaded(window: &gpui::Window, loaded: impl Fn() + 'static) -> Option<Self> {
        Self::with_events(window, loaded, || {}, |_| {})
    }

    /// As `with_loaded`, with `ended` called when the process drawing the page has gone:
    /// the view is blank from then on, until a page is loaded in it again. `hovered` gets
    /// the link under the pointer each time that changes.
    pub fn with_events(
        window: &gpui::Window,
        loaded: impl Fn() + 'static,
        ended: impl Fn() + 'static,
        hovered: impl Fn(Option<String>) + 'static,
    ) -> Option<Self> {
        let mark = mark();
        let account = Rc::new(RefCell::new(None::<String>));
        let keyboard = Rc::new(Cell::new(false));
        let zoom = Rc::new(Cell::new(1f32));
        // The app's window, which the page's scrolling goes to (set once the view is made).
        let host = Rc::new(Cell::new(HWND::default()));
        let served: Served = Arc::default();
        // Neither of wry's navigation handlers, as they are not told whether it was a
        // click: `click::watch` has its own. (wry still refuses every pop-up.) Nothing a
        // mail points at is downloaded, and the view does not take the keyboard when made.
        // JavaScript stays on: WebView2 would run none of Nimbra's own listeners (the
        // scroll hand-off, `dark_mail.js`) without it. The page's policy (`script-src
        // 'none'`) stops every script of the mail's.
        let builder = WebViewBuilder::new()
            .with_incognito(true)
            .with_devtools(false)
            .with_visible(false)
            .with_download_started_handler(|_, _| false)
            .with_focused(false)
            .with_initialization_script(PAGE_SCRIPT)
            .with_initialization_script(dark_script(&mark))
            .with_https_scheme(true)
            .with_custom_protocol(PAGE_SCHEME.into(), {
                let served = served.clone();
                move |_, request: Request<Vec<u8>>| serve(&served, request.uri().path())
            })
            .with_ipc_handler({
                let (zoom, host) = (zoom.clone(), host.clone());
                move |request| wheel(request.body(), zoom.get(), host.get())
            })
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    loaded();
                }
            });
        let from = window.window_handle();
        // WebView2 pumps the window's messages while it is made: the app's own tasks wait
        // until it is done, as the app is borrowed here (a render).
        let (view, loads) = gpui_platform_windows::hold_main_thread_tasks(|| {
            let view = builder.build_as_child(window).ok()?;
            // Without the check there is no view at all (the reader shows the mail instead).
            let loads = click::watch(&view, account.clone(), from)?;
            events::watch(&view, keyboard.clone(), ended, hovered);
            Some((view, loads))
        })?;
        // SAFETY: the live window wry made, a child of the app's.
        host.set(
            unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(view.hwnd()) }
                .unwrap_or_default(),
        );
        Some(Self {
            view,
            loads,
            account,
            keyboard,
            zoom,
            mark,
            darkened: Cell::new(false),
            shown: Cell::new(false),
            placed: Cell::new(false),
            hole: Cell::new(None),
            left: Cell::new(0.),
            last: Cell::new(None),
            anchor: Cell::new(0.),
            applied: Cell::new(None),
            served,
            pages: Cell::new(0),
        })
    }

    /// The app's notices are pop-up windows of their own here, above the view
    /// (`menus::NOTICES_IN_WINDOW`): nothing to cut for them.
    pub fn set_notches(&self, _notches: &[(f32, f32, f32, f32)]) {}

    /// Leaves a rounded hole in the view (window points) where something of the app's
    /// own sits on top of the email, such as a floating reply: the app shows through it
    /// and clicks there reach the app. `None` closes it.
    pub fn set_hole(&self, hole: Option<Bounds>) {
        if self.hole.replace(hole) != hole {
            self.place_again();
        }
    }

    /// Something of the app's own floats over the window from its left edge to `left`
    /// (window points; 0 for nothing), such as the hidden sidebar sliding in: the view is
    /// cut short of it, so the app shows there in full and takes the clicks. Only the
    /// region moves, never the page, so the email is not laid out again.
    pub fn set_left(&self, left: f32) {
        if (self.left.replace(left) - left).abs() >= 0.01 {
            self.place_again();
        }
    }

    fn place_again(&self) {
        if let Some((full, clip)) = self.last.get() {
            self.place(full, clip);
        }
    }

    /// Loads a mail of `account` (its id; `None` for a page that is not one).
    pub fn show(&self, body: &str, images: bool, account: Option<&str>) {
        self.account.replace(account.map(str::to_string));
        self.load(&document_with(
            body,
            images,
            &head(&self.mark, self.darkened.get()),
        ));
    }

    /// Loads a whole page made by the app as it is, with its own policy: the print
    /// page (`print::document`).
    pub fn show_page(&self, page: &str) {
        self.account.replace(None);
        self.load(page);
    }

    fn load(&self, html: &str) {
        // A new page starts at its top.
        self.anchor.set(0.);
        self.applied.set(None);
        self.loads.set(self.loads.get() + 1);
        // The last page served goes, with any large picture in it.
        if let Ok(mut page) = self.served.lock() {
            *page = None;
        }
        let loaded = (fits_as_string(html) && self.view.load_html(html).is_ok())
            || self.load_served(html)
            || {
                log::warn!("an email of {} bytes could not be shown", html.len());
                self.view
                    .load_html(&document_with(
                        &too_large(),
                        false,
                        &head(&self.mark, self.darkened.get()),
                    ))
                    .is_ok()
            };
        if !loaded {
            self.loads.set(self.loads.get().saturating_sub(1));
        }
        self.place_again();
    }

    /// Loads `html` from the app's own address (`serve`), for a page too large to hand
    /// over as a string.
    fn load_served(&self, html: &str) -> bool {
        let n = self.pages.get() + 1;
        self.pages.set(n);
        let Ok(mut page) = self.served.lock() else {
            return false;
        };
        *page = Some((n, Arc::from(html.as_bytes())));
        drop(page);
        let shown = self
            .view
            .load_url(&format!("https://{PAGE_HOST}/{n}"))
            .is_ok();
        if !shown && let Ok(mut page) = self.served.lock() {
            *page = None;
        }
        shown
    }

    /// Asks the print page whether it is ready (`print::READY`); `answer` gets what
    /// it says.
    pub fn when_ready(&self, answer: impl Fn(String) + Send + 'static) {
        let _ = self
            .view
            .evaluate_script_with_callback(crate::print::READY, answer);
    }

    /// Position and size in window points, all of it shown.
    pub fn set_bounds(&self, x: f32, y: f32, width: f32, height: f32) {
        self.apply((x, y, width, height), None, None);
    }

    /// Places the whole email at `full` (window points) and shows only the part of it
    /// inside `clip`, such as the scrolling column it is in: nothing outside `clip` is
    /// drawn or takes a click.
    pub fn place(&self, full: Bounds, clip: Bounds) {
        self.last.set(Some((full, clip)));
        let seen = visible_part(full, clip, self.left.get());
        let height = full.3.clamp(1., TALLEST);
        let anchor = anchor_for(self.anchor.get(), seen, full, height);
        if (anchor - self.anchor.get()).abs() > 0.25 {
            self.anchor.set(anchor);
            self.scroll_to(anchor);
        }
        let frame = (full.0, full.1 + anchor, full.2, height);
        self.apply(frame, Some(seen), self.hole.get());
        // The first time it is in place: shown now if it was asked to be meanwhile.
        if !self.placed.replace(true) && self.shown.get() {
            let _ = self.view.set_visible(true);
        }
    }

    /// Scrolls the page to `anchor` points down the email (sideways it stays).
    fn scroll_to(&self, anchor: f32) {
        let css = anchor / self.zoom.get().max(0.01);
        let _ = self
            .view
            .evaluate_script(&format!("window.scrollTo(window.scrollX,{css})"));
    }

    /// Puts the view window at `frame` (window points) with only `seen` of it showing,
    /// less `hole`; all of it with `seen` `None`.
    fn apply(&self, frame: Bounds, seen: Option<Bounds>, hole: Option<Bounds>) {
        let hwnd = self.view.hwnd();
        // SAFETY: the live window wry made.
        let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) } as f32 / 96.;
        let scale = if scale > 0. { scale } else { 1. };
        let px = |v: f32| (v * scale).round() as i32;
        let (left, top) = (px(frame.0), px(frame.1));
        let at = (
            left,
            top,
            px(frame.0 + frame.2).max(left + 1),
            px(frame.1 + frame.3).max(top + 1),
        );
        let local = |b: Bounds| {
            (
                px(b.0) - left,
                px(b.1) - top,
                px(b.0 + b.2) - left,
                px(b.1 + b.3) - top,
            )
        };
        let seen = seen.map(local);
        let hole = hole.filter(|h| h.2 > 0. && h.3 > 0.).map(local);
        let state = (at, seen, hole);
        let before = self.applied.replace(Some(state));
        if before == Some(state) {
            return;
        }
        if before.map(|(at, _, _)| at) != Some(at) {
            let _ = self.view.set_bounds(Rect {
                position: PhysicalPosition::new(at.0, at.1).into(),
                size: PhysicalSize::new(at.2 - at.0, at.3 - at.1).into(),
            });
        }
        // SAFETY: the live window wry made.
        unsafe { region::set(hwnd, seen, hole, px(HOLE_RADIUS * 2.)) };
    }

    /// Clear or as it is: only the Mac's web view can be drawn clear while it paints, to
    /// show the picture under it (`mail_views`). Here it always shows.
    pub fn set_opaque(&self, _opaque: bool) {}

    /// A picture of the page's top `height` points: only the Mac's web view makes one
    /// (the picture an email opens with at the next launch). Here none, so an email opens
    /// as it did before.
    pub fn snapshot_top(&self, _height: f32, answer: impl Fn(Option<Vec<u8>>) + 'static) {
        answer(None);
    }

    /// A picture of the whole email as it is drawn now (PNG), for `answer`; `None` when
    /// WebView2 made none. The app draws it in the email's place while things move
    /// (`reading::email_frame`), as the app's drawing and the web view's reach the screen
    /// at different times. Only asked of emails no taller than the view (`TALLEST`).
    pub fn snapshot(&self, answer: impl Fn(Option<Vec<u8>>) + 'static) {
        let answer = Rc::new(answer);
        let webview = self.view.webview();
        // SAFETY: on the UI thread, with the live webview; the stream lives in the handler
        // until WebView2 has written to it and called it.
        let asked = unsafe {
            let Ok(stream) = windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal(
                windows::Win32::Foundation::HGLOBAL::default(),
                true,
            ) else {
                answer(None);
                return;
            };
            let (written, told) = (stream.clone(), answer.clone());
            let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                told(result.ok().and_then(|()| read_all(&written)));
                Ok(())
            }));
            webview.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &handler,
            )
        };
        if asked.is_err() {
            answer(None);
        }
    }

    /// Asks how tall the email is (points, at the current zoom); `answer` gets it once
    /// the page has worked it out.
    pub fn measure(&self, answer: impl Fn(f32) + Send + 'static) {
        let zoom = self.zoom.get();
        let _ = self
            .view
            .evaluate_script_with_callback(super::MEASURE, move |result| {
                if let Some(height) = super::measured(&result, zoom) {
                    answer(height);
                }
            });
    }

    /// Whether the keyboard is in the email (it was clicked last), for Ctrl+C.
    pub fn focused(&self) -> bool {
        self.shown.get() && self.keyboard.get()
    }

    /// Sizes the email up or down with the mail text size (1 is as the sender made it).
    pub fn set_zoom(&self, zoom: f32) {
        if self.zoom.replace(zoom) != zoom {
            let _ = self.view.zoom(f64::from(zoom));
        }
    }

    /// Gives the keyboard back to the app's own view. A click in the email gives it to
    /// the web view, and hiding the view (a panel opening over it) does not take it back.
    pub fn blur(&self) {
        let _ = self.view.focus_parent();
    }

    pub fn set_visible(&self, visible: bool) {
        if !visible && self.keyboard.get() {
            self.blur();
        }
        self.shown.set(visible);
        let _ = self.view.set_visible(visible && self.placed.get());
    }

    /// Ctrl+C: copies what is selected in the email, as WebView2 does itself (text with
    /// its formatting). Typed in the email, the key goes to WebView2 directly; this is for
    /// the app's own copy while the email has the keyboard. False when it isn't on screen.
    pub fn copy(&self) -> bool {
        if !self.shown.get() {
            return false;
        }
        for kind in ["keyDown", "keyUp"] {
            let commands = if kind == "keyDown" {
                r#","commands":["copy"]"#
            } else {
                ""
            };
            devtools(
                &self.view,
                "Input.dispatchKeyEvent",
                &format!(r#"{{"type":"{kind}"{commands}}}"#),
            );
        }
        true
    }

    /// Opens the system print dialog for what the view shows; the page sets the paper's
    /// margins itself (`print::document`).
    pub fn print(&self) {
        let webview = self.view.webview();
        // SAFETY: on the UI thread, with the live webview.
        let shown = unsafe {
            webview
                .cast::<ICoreWebView2_16>()
                .and_then(|view| view.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER))
        };
        if shown.is_err() {
            let _ = self.view.print();
        }
    }

    /// Makes the page see a light or dark colour scheme, following the app's theme rather
    /// than the system's (this view only). Emails that ship dark-mode styles then use them;
    /// with `darken`, light emails get a dark page too. Takes effect at the next `show`.
    pub fn set_dark(&self, dark: bool, darken: bool) {
        let darkened = dark && darken;
        self.darkened.set(darkened);
        let _ = self
            .view
            .set_background_color(if darkened { dark_surface() } else { WHITE });
        // nimbra-ai: an email not darkened is shown as on a light system (its light design,
        // on white), so with Darken emails off every email reads on white in the dark theme.
        let scheme = if darkened { "dark" } else { "light" };
        devtools(
            &self.view,
            "Emulation.setEmulatedMedia",
            &format!(r#"{{"features":[{{"name":"prefers-color-scheme","value":"{scheme}"}}]}}"#),
        );
    }
}

impl Drop for HtmlView {
    fn drop(&mut self) {
        // A view dropped while it has the keyboard would keep it.
        if self.keyboard.get() {
            self.blur();
        }
    }
}

/// Calls a DevTools method on the view's page; nothing is waited for.
fn devtools(view: &WebView, method: &str, parameters: &str) {
    let webview = view.webview();
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
    // SAFETY: on the UI thread, with the live webview.
    let _ = unsafe {
        webview.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(parameters),
            &handler,
        )
    };
}

/// Everything in `stream`, from its start.
fn read_all(stream: &windows::Win32::System::Com::IStream) -> Option<Vec<u8>> {
    use windows::Win32::System::Com::STREAM_SEEK_SET;
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    // SAFETY: a live stream, read into a buffer of the size given.
    unsafe {
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        loop {
            let mut read = 0u32;
            stream
                .Read(
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    Some(&mut read),
                )
                .ok()
                .ok()?;
            if read == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..read as usize]);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The page's scrolling (`PAGE_SCRIPT`), handed to the app's window `host` as the wheel
/// turning where the pointer is, so what is under it scrolls as anywhere else in the app.
fn wheel(message: &str, zoom: f32, host: HWND) {
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, PostMessageW, SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        SystemParametersInfoW, WM_MOUSEWHEEL,
    };
    if host.is_invalid() {
        return;
    }
    let mut lines = 3u32;
    let mut point = POINT::default();
    // SAFETY: plain system calls into locals; `host` is the app's window.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&mut lines as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        // A page at a time (u32::MAX) reads as the usual three lines.
        if lines == u32::MAX {
            lines = 3;
        }
        let Some(units) = wheel_units(message, zoom, lines) else {
            return;
        };
        if GetCursorPos(&mut point).is_err() {
            return;
        }
        let wparam = WPARAM(usize::from(units as u16) << 16);
        // Screen coordinates, each in 16 bits (signed: a screen left of the main one).
        let lparam =
            LPARAM(((u32::from(point.y as u16) << 16) | u32::from(point.x as u16)) as isize);
        let _ = PostMessageW(Some(host), WM_MOUSEWHEEL, wparam, lparam);
    }
}

/// What WebView2 tells: where the keyboard is, and the page's process going.
mod events {
    use super::*;
    use windows::core::PWSTR;

    pub(super) fn watch(
        view: &WebView,
        keyboard: Rc<Cell<bool>>,
        ended: impl Fn() + 'static,
        hovered: impl Fn(Option<String>) + 'static,
    ) {
        let controller = view.controller();
        let webview = view.webview();
        let mut token = 0i64;
        let (got, lost) = (keyboard.clone(), keyboard);
        let got = FocusChangedEventHandler::create(Box::new(move |_, _| {
            got.set(true);
            Ok(())
        }));
        let lost = FocusChangedEventHandler::create(Box::new(move |_, _| {
            lost.set(false);
            Ok(())
        }));
        let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // SAFETY: WebView2 calls this on the UI thread with live arguments.
            unsafe { args.ProcessFailedKind(&mut kind)? };
            if [
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
            ]
            .contains(&kind)
            {
                ended();
            }
            Ok(())
        }));
        // SAFETY: on the UI thread, with the live controller and webview wry has just built.
        unsafe {
            let _ = controller.add_GotFocus(&got, &mut token);
            let _ = controller.add_LostFocus(&lost, &mut token);
            let _ = webview.add_ProcessFailed(&failed, &mut token);
        }
        // The link under the pointer: WebView2's own status bubble is off (wry turns it
        // off), and it says what the bubble would.
        let status = StatusBarTextChangedEventHandler::create(Box::new(move |sender, _| {
            let Some(sender) = sender else { return Ok(()) };
            // SAFETY: WebView2 calls this on the UI thread with the live webview. The text
            // is its allocation, which `take_pwstr` frees.
            let text = unsafe {
                let mut text = PWSTR::null();
                sender
                    .cast::<ICoreWebView2_12>()?
                    .StatusBarText(&mut text)?;
                webview2_com::take_pwstr(text)
            };
            hovered(peeked(Some(&text)));
            Ok(())
        }));
        // SAFETY: as above.
        unsafe {
            if let Ok(webview) = webview.cast::<ICoreWebView2_12>() {
                let _ = webview.add_StatusBarTextChanged(&status, &mut token);
            }
        }
    }
}

/// What of the view window shows and takes clicks.
mod region {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, RGN_DIFF, SetWindowRgn,
    };

    use super::Px;

    /// Only `seen` (the window's own pixels), less a hole with rounded corners `round`
    /// across; all of the window with `seen` `None`.
    ///
    /// # Safety
    /// Main thread, with a live window of the app's.
    pub(super) unsafe fn set(hwnd: HWND, seen: Option<Px>, hole: Option<Px>, round: i32) {
        unsafe {
            let Some((left, top, right, bottom)) = seen else {
                SetWindowRgn(hwnd, None, true);
                return;
            };
            let shown = CreateRectRgn(left, top, right.max(left), bottom.max(top));
            if shown.is_invalid() {
                return;
            }
            if let Some((left, top, right, bottom)) = hole {
                // No rounder than the hole is across.
                let round = round.min(right - left).min(bottom - top);
                // The rounded rectangle leaves out its right and bottom edges.
                let cut = CreateRoundRectRgn(left, top, right + 1, bottom + 1, round, round);
                if !cut.is_invalid() {
                    CombineRgn(Some(shown), Some(shown), Some(cut), RGN_DIFF);
                    let _ = DeleteObject(cut.into());
                }
            }
            // The window owns the region from here on.
            SetWindowRgn(hwnd, Some(shown), true);
        }
    }
}

/// WebView2 says whether a navigation was the user's; wry does not pass that on. So this
/// is the view's only navigation handler. Each one is cancelled until shown to be a load
/// of ours, and whatever cannot be read stays cancelled.
mod click {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use webview2_com::{NavigationStartingEventHandler, NewWindowRequestedEventHandler};
    use windows::core::{BOOL, PWSTR};
    use wry::{WebView, WebViewExtWindows as _};

    use super::super::{Navigation, follow_link, navigation};

    pub(super) fn watch(
        view: &WebView,
        account: Rc<RefCell<Option<String>>>,
        window: gpui::AnyWindowHandle,
    ) -> Option<Rc<Cell<u32>>> {
        let loads = Rc::new(Cell::new(0));
        let webview = view.webview();
        let mut token = 0i64;
        let pending = loads.clone();
        let follow = Rc::new(move |link: &str| follow_link(link, account.borrow().clone(), window));
        let (followed, popped) = (follow.clone(), follow);
        let starting = NavigationStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            // SAFETY: WebView2 calls this on the UI thread with live arguments. The URI
            // is its allocation, which `take_pwstr` frees.
            unsafe {
                args.SetCancel(true)?;
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let uri = webview2_com::take_pwstr(uri);
                let mut clicked = BOOL::default();
                args.IsUserInitiated(&mut clicked)?;
                match navigation(&uri, clicked.as_bool(), pending.get()) {
                    Navigation::Load => {
                        args.SetCancel(false)?;
                        pending.set(pending.get().saturating_sub(1));
                    }
                    Navigation::Open => followed(&uri),
                    Navigation::Stop => {}
                }
            }
            Ok(())
        }));
        let pop_up = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            // SAFETY: as above.
            unsafe {
                args.SetHandled(true)?;
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let uri = webview2_com::take_pwstr(uri);
                let mut clicked = BOOL::default();
                args.IsUserInitiated(&mut clicked)?;
                if navigation(&uri, clicked.as_bool(), 0) == Navigation::Open {
                    popped(&uri);
                }
            }
            Ok(())
        }));
        // SAFETY: on the UI thread, with the live webview wry has just built.
        unsafe {
            webview.add_NavigationStarting(&starting, &mut token).ok()?;
            webview.add_NewWindowRequested(&pop_up, &mut token).ok()?;
        }
        Some(loads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_too_large_for_a_string_is_served() {
        assert!(fits_as_string(&"a".repeat(LARGEST_STRING / 2)));
        assert!(!fits_as_string(&"a".repeat(LARGEST_STRING / 2 + 1)));
        // Counted in UTF-16: a character outside the BMP is two units.
        assert!(fits_as_string(&"é".repeat(LARGEST_STRING / 2)));
        assert!(!fits_as_string(&"😀".repeat(LARGEST_STRING / 4 + 1)));
        let served: Served = Arc::new(Mutex::new(Some((3, Arc::from(&b"<p>Hi</p>"[..])))));
        let page = serve(&served, "/3");
        assert_eq!(page.status(), 200);
        assert_eq!(&page.body()[..], b"<p>Hi</p>");
        assert_eq!(page.headers()[header::REFERRER_POLICY], "no-referrer");
        // Only the page last handed over, at its own path.
        for path in ["/2", "/4", "/", "/3/x", "/03", ""] {
            assert_eq!(serve(&served, path).status(), 404, "{path}");
        }
        assert_eq!(serve(&Arc::default(), "/3").status(), 404);
    }

    #[test]
    fn the_page_scroll_becomes_wheel_units() {
        // A notch: 100 CSS pixels at three lines, down.
        assert_eq!(wheel_units("wheel 100 0", 1., 3), Some(-120));
        assert_eq!(wheel_units("wheel -100 0", 1., 3), Some(120));
        // Zoomed in, the same notch is fewer CSS pixels.
        assert_eq!(wheel_units("wheel 50 0", 2., 3), Some(-120));
        // Lines and pages.
        assert_eq!(wheel_units("wheel 3 1", 1., 3), Some(-120));
        assert_eq!(wheel_units("wheel 1 2", 1., 3), Some(-120));
        // Anything else is nothing.
        for message in [
            "wheel 0 0",
            "wheel NaN 0",
            "wheel inf 0",
            "wheel 1 3",
            "wheel 1",
            "wheel 1 0 0",
            "scroll 1 0",
            "",
        ] {
            assert_eq!(wheel_units(message, 1., 3), None, "{message}");
        }
        // Huge ones are held to what a message can carry.
        assert_eq!(wheel_units("wheel -1e12 0", 1., 3), Some(i16::MAX));
    }
}
