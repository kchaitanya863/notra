//! Generic C-ABI Native Bridge for Notra.
//!
//! Allows Swift (macOS/iOS), Kotlin (Android), C/C++ (Linux/Windows), Dart/Flutter,
//! and Python apps to embed the exact same offline-first SQLite + Neon DB sync Rust core.

use notra_core::{dispatch_command, NotraCommand, NotraEngine, NotraResponse};
use notra_storage_sqlite::SqliteStore;
use notra_sync_neon::{build_neon_transport, NeonTransportMode};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

const VERSION_CSTR: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

pub type NotraEventCallback = extern "C" fn(event_json: *const c_char, user_data: *mut c_void);

struct SendPtr(*mut c_void);
unsafe impl Send for SendPtr {}

pub struct NotraHandle {
    runtime: Runtime,
    engine: Arc<NotraEngine>,
    listener_task: Mutex<Option<JoinHandle<()>>>,
}

fn to_c_string(s: String) -> *mut c_char {
    let clean = s.replace('\0', "");
    CString::new(clean)
        .unwrap_or_else(|_| CString::new("{\"ok\":false,\"error\":\"null byte\"}").unwrap())
        .into_raw()
}

fn response_to_c(resp: NotraResponse) -> *mut c_char {
    let json = serde_json::to_string(&resp)
        .unwrap_or_else(|e| format!("{{\"ok\":false,\"error\":\"{e}\"}}"));
    to_c_string(json)
}

#[no_mangle]
pub extern "C" fn notra_version() -> *const c_char {
    VERSION_CSTR.as_ptr() as *const c_char
}

/// # Safety
/// `db_path` must be a valid NUL-terminated UTF-8 C string. `device_id` may be null.
#[no_mangle]
pub unsafe extern "C" fn notra_open(
    db_path: *const c_char,
    device_id: *const c_char,
) -> *mut NotraHandle {
    if db_path.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(path_str) = CStr::from_ptr(db_path).to_str() else {
        return std::ptr::null_mut();
    };
    let dev_id = if device_id.is_null() {
        None
    } else {
        CStr::from_ptr(device_id)
            .to_str()
            .ok()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };

    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return std::ptr::null_mut();
    };

    let store_res = if path_str == ":memory:" {
        SqliteStore::open_in_memory()
    } else {
        SqliteStore::open(path_str)
    };
    let Ok(store) = store_res else {
        return std::ptr::null_mut();
    };

    let engine_res = runtime.block_on(NotraEngine::new(Arc::new(store), None, dev_id));
    let Ok(engine) = engine_res else {
        return std::ptr::null_mut();
    };

    Box::into_raw(Box::new(NotraHandle {
        runtime,
        engine: Arc::new(engine),
        listener_task: Mutex::new(None),
    }))
}

/// # Safety
/// `handle` must be a valid pointer returned by `notra_open`.
#[no_mangle]
pub unsafe extern "C" fn notra_configure_neon(
    handle: *mut NotraHandle,
    neon_url: *const c_char,
    mode: *const c_char,
) -> *mut c_char {
    if handle.is_null() {
        return response_to_c(NotraResponse::err("Null NotraHandle"));
    }
    let h = &*handle;
    let url_str = if neon_url.is_null() {
        ""
    } else {
        match CStr::from_ptr(neon_url).to_str() {
            Ok(s) => s.trim(),
            Err(_) => return response_to_c(NotraResponse::err("Invalid UTF-8 neon_url")),
        }
    };

    if url_str.is_empty() {
        h.engine.set_transport(None);
        let status = h.runtime.block_on(h.engine.sync_status());
        return match status {
            Ok(s) => response_to_c(NotraResponse::success(s)),
            Err(e) => response_to_c(NotraResponse::err(e.to_string())),
        };
    }

    let mode_str = if mode.is_null() {
        "postgres_wire"
    } else {
        CStr::from_ptr(mode).to_str().unwrap_or("postgres_wire")
    };
    let transport_mode = match mode_str {
        "neon_http_sql" | "http" => NeonTransportMode::NeonHttpSql,
        _ => NeonTransportMode::PostgresWire,
    };

    match build_neon_transport(url_str, transport_mode) {
        Ok(transport) => {
            h.engine.set_transport(Some(transport));
            let status = h.runtime.block_on(h.engine.sync_status());
            match status {
                Ok(s) => response_to_c(NotraResponse::success(s)),
                Err(e) => response_to_c(NotraResponse::err(e.to_string())),
            }
        }
        Err(e) => response_to_c(NotraResponse::err(e.to_string())),
    }
}

/// # Safety
/// `handle` must be valid; `command_json` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn notra_dispatch_json(
    handle: *mut NotraHandle,
    command_json: *const c_char,
) -> *mut c_char {
    if handle.is_null() || command_json.is_null() {
        return response_to_c(NotraResponse::err("Null handle or command_json"));
    }
    let h = &*handle;
    let Ok(cmd_str) = CStr::from_ptr(command_json).to_str() else {
        return response_to_c(NotraResponse::err("Invalid UTF-8 command_json"));
    };

    let cmd: NotraCommand = match serde_json::from_str(cmd_str) {
        Ok(c) => c,
        Err(e) => {
            return response_to_c(NotraResponse::err(format!("Invalid command JSON: {e}")));
        }
    };

    let resp = h.runtime.block_on(dispatch_command(&h.engine, cmd));
    response_to_c(resp)
}

/// # Safety
/// `handle` must be valid; `callback` and `user_data` must remain valid until unregistered or closed.
#[no_mangle]
pub unsafe extern "C" fn notra_register_event_callback(
    handle: *mut NotraHandle,
    callback: Option<NotraEventCallback>,
    user_data: *mut c_void,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    let h = &*handle;
    let mut guard = h.listener_task.lock().unwrap();
    if let Some(prev) = guard.take() {
        prev.abort();
    }
    if let Some(cb) = callback {
        let mut rx = h.engine.subscribe();
        let ptr = SendPtr(user_data);
        let task = h.runtime.spawn(async move {
            let ptr = ptr;
            while let Ok(evt) = rx.recv().await {
                if let Ok(json) = serde_json::to_string(&evt) {
                    if let Ok(cstr) = CString::new(json) {
                        cb(cstr.as_ptr(), ptr.0);
                    }
                }
            }
        });
        *guard = Some(task);
    }
    0
}

/// # Safety
/// `ptr` must have been returned by a `notra_*` function or be null.
#[no_mangle]
pub unsafe extern "C" fn notra_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

/// # Safety
/// `handle` must be a valid pointer returned by `notra_open` and never used again after close.
#[no_mangle]
pub unsafe extern "C" fn notra_close(handle: *mut NotraHandle) {
    if !handle.is_null() {
        let boxed = Box::from_raw(handle);
        if let Some(task) = boxed.listener_task.lock().unwrap().take() {
            task.abort();
        }
        drop(boxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_ffi_end_to_end_lifecycle() {
        unsafe {
            let ver = CStr::from_ptr(notra_version()).to_str().unwrap();
            assert!(!ver.is_empty());

            let path = CString::new(":memory:").unwrap();
            let dev = CString::new("swift-test-device").unwrap();
            let handle = notra_open(path.as_ptr(), dev.as_ptr());
            assert!(!handle.is_null());

            let seed_cmd = CString::new(r#"{"cmd":"ensure_seeded"}"#).unwrap();
            let seed_ptr = notra_dispatch_json(handle, seed_cmd.as_ptr());
            let seed_str = CStr::from_ptr(seed_ptr).to_str().unwrap().to_string();
            notra_free_string(seed_ptr);
            let parsed: serde_json::Value = serde_json::from_str(&seed_str).unwrap();
            assert_eq!(parsed["ok"], true);
            let ws_id = parsed["data"]["id"].as_str().unwrap();

            let search_cmd = CString::new(format!(
                r#"{{"cmd":"search","args":{{"workspace_id":"{ws_id}","query":"Neon","limit":10}}}}"#
            ))
            .unwrap();
            let search_ptr = notra_dispatch_json(handle, search_cmd.as_ptr());
            let search_str = CStr::from_ptr(search_ptr).to_str().unwrap().to_string();
            notra_free_string(search_ptr);
            let search_val: serde_json::Value = serde_json::from_str(&search_str).unwrap();
            assert_eq!(search_val["ok"], true);
            assert!(!search_val["data"].as_array().unwrap().is_empty());

            notra_close(handle);
        }
    }
}
