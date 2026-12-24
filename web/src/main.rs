//! The functions `docs/demo-worker.js` calls (S-104). Each one returns the
//! screen as the guide's HTML, "" after the user quit vdrs, or `!` and a
//! message when the call failed. The returned text lives until the next call.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_int};

use anyhow::{Context, Result};
use tokio::runtime::Runtime;
use visidata_rs::app::driver::Driver;

struct Demo {
    rt: Runtime,
    /// `None` before the first open, and after an open that failed.
    vdrs: Option<Driver>,
}

thread_local! {
    static DEMO: RefCell<Option<Demo>> = const { RefCell::new(None) };
    static REPLY: RefCell<CString> = RefCell::default();
}

/// Screen columns: the width of the guide's recordings.
const COLUMNS: u16 = 100;

// Emscripten keeps the runtime after `main` returns, so the exports work.
fn main() {}

/// Open `path` on a new screen with `rows` rows. It drops the app that was open.
#[unsafe(no_mangle)]
pub extern "C" fn demo_open(path: *const c_char, rows: c_int) -> *const c_char {
    let path = text(path);
    reply(|demo| {
        demo.vdrs = None;
        let rows = u16::try_from(rows).context("rows")?;
        demo.vdrs = Some(demo.rt.block_on(Driver::open(path.as_ref(), COLUMNS, rows))?);
        Ok(())
    })
}

/// Press key tokens, separated by spaces: `g g`, `<C-d>`.
#[unsafe(no_mangle)]
pub extern "C" fn demo_keys(keys: *const c_char) -> *const c_char {
    let keys = text(keys);
    reply(|Demo { rt, vdrs }| rt.block_on(vdrs.as_mut().context("no file open")?.keys(&keys)))
}

/// Type `line` into the open prompt, without Enter.
#[unsafe(no_mangle)]
pub extern "C" fn demo_type(line: *const c_char) -> *const c_char {
    let line = text(line);
    reply(|Demo { rt, vdrs }| rt.block_on(vdrs.as_mut().context("no file open")?.type_text(&line)))
}

fn text(s: *const c_char) -> String {
    // SAFETY: `ccall` passes a NUL-terminated string that lives for the call.
    unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
}

fn reply(call: impl FnOnce(&mut Demo) -> Result<()>) -> *const c_char {
    let html = DEMO.with_borrow_mut(|slot| {
        let demo = match slot {
            Some(demo) => demo,
            None => {
                let rt = tokio::runtime::Builder::new_current_thread().enable_time().build();
                slot.insert(Demo { rt: rt.context("tokio")?, vdrs: None })
            }
        };
        call(demo)?;
        let vdrs = demo.vdrs.as_ref().context("no file open")?;
        Ok(if vdrs.has_quit() { String::new() } else { vdrs.html() })
    });
    let html = html.unwrap_or_else(|e: anyhow::Error| format!("!{e:#}"));
    REPLY.with_borrow_mut(|r| {
        *r = CString::new(html.replace('\0', "")).unwrap_or_default();
        r.as_ptr()
    })
}
