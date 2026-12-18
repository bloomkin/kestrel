use crate::{Kestrel, network::Status, updater};
use serde::Deserialize;
use serde_json::json;
use std::ffi::{CStr, CString, c_char};

#[derive(Deserialize)]
pub enum Action {
    Ready,
    Add {
        device: String,
        alias: Option<String>,
    },
    Rename {
        id: usize,
        alias: Option<String>,
    },
    Disconnect(usize),
    Reconnect(usize),
    Forget(usize),
    SignIn(usize),
    Cancel(usize),
    RetryRouting,
}

unsafe extern "C" {
    fn kestrel_run_menu(
        callback: extern "C" fn(*const c_char),
        start: extern "C" fn() -> bool,
        check: extern "C" fn(),
    );
    fn kestrel_update_menu(data: *const u8, len: usize);
    fn kestrel_open_url(url: *const c_char) -> bool;
}

thread_local! {
    static HANDLER: std::cell::OnceCell<Box<dyn Fn(Action)>> = std::cell::OnceCell::new();
}

pub fn run(handler: impl Fn(Action) + 'static) {
    extern "C" fn start() -> bool {
        updater::start()
    }
    extern "C" fn check() {
        updater::check();
    }
    extern "C" fn receive(message: *const c_char) {
        // Swift lends us a NUL-terminated JSON string during the callback.
        let bytes = unsafe { CStr::from_ptr(message) }.to_bytes();
        match serde_json::from_slice(bytes) {
            Ok(action) => HANDLER.with(|handler| handler.get().unwrap()(action)),
            Err(error) => eprintln!("kestrel: invalid menu action: {error}"),
        }
    }
    HANDLER.with(|slot| assert!(slot.set(Box::new(handler)).is_ok()));
    // AppKit runs on this thread and delivers all callbacks here.
    unsafe { kestrel_run_menu(receive, start, check) }
}

pub fn open_url(url: &str) -> bool {
    CString::new(url).is_ok_and(|url| unsafe { kestrel_open_url(url.as_ptr()) })
}

pub fn update(app: &Kestrel) {
    let tailnets: Vec<_> = app
        .profiles
        .iter()
        .map(|p| {
            let (state, error) = match &p.status {
                Status::Connected { .. } => ("connected", None),
                Status::Disconnected => ("disconnected", None),
                Status::Connecting => ("connecting", None),
                Status::SignIn(_) => ("signIn", None),
                Status::Failed(message) => ("failed", Some(message)),
            };
            json!({
                "id": p.id, "name": p.name, "alias": p.alias, "device": p.device,
                "state": state, "error": error, "count": p.peers.len()
            })
        })
        .collect();
    let data = serde_json::to_vec(&json!({
        "tailnets": tailnets,
        "offline": app.offline,
        "canAdd": app.store.is_some(),
        "error": app.error,
        "routingError": app.tunnel_status.as_ref().filter(|_| app.tunnel.is_none())
    }))
    .unwrap();
    // Swift copies the bytes before dispatching to the main queue.
    unsafe { kestrel_update_menu(data.as_ptr(), data.len()) }
}
