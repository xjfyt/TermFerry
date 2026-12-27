//! Native request and event bridge for the TermFerry mobile hosts.
use std::ffi::{CStr, CString, c_char};
use zeroize::Zeroize;
#[cfg(target_os = "android")]
use zeroize::Zeroizing;

mod bridge;
mod browser;
mod files;
mod identity;
mod session;
mod sync;
mod transfer;
mod tunnels;

const FAILURE: &str = r#"{"ok":false,"error":"invalid"}"#;

type Handler = fn(&[u8]) -> String;

fn dispatch(request: &[u8]) -> String {
    run(|| bridge::submit(request))
}

fn synchronize(request: &[u8]) -> String {
    run(|| sync::submit(request))
}

fn prepare_key(request: &[u8]) -> String {
    run(|| identity::prepare(request))
}

fn run(handle: impl FnOnce() -> Result<String, &'static str> + std::panic::UnwindSafe) -> String {
    match std::panic::catch_unwind(handle) {
        Ok(Ok(response)) => response,
        Ok(Err(code)) => serde_json::json!({"ok":false, "error":code}).to_string(),
        Err(_) => FAILURE.into(),
    }
}

fn response(json: Option<&CStr>, handle: Handler) -> *mut c_char {
    let result = match json {
        Some(json) => handle(json.to_bytes()),
        None => FAILURE.to_owned(),
    };
    CString::new(result).unwrap().into_raw()
}

/// Submit a single UTF-8 JSON command. Free the returned JSON using tf_free.
///
/// # Safety
/// The request must be null or a readable, NUL-terminated byte string for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tf_request(json: *const c_char) -> *mut c_char {
    // SAFETY: the host keeps its NUL-terminated buffer alive through this call.
    let request = (!json.is_null()).then(|| unsafe { CStr::from_ptr(json) });
    response(request, dispatch)
}

/// Generate or validate an OpenSSH key for native storage. Never send the
/// response to the WebView. Free the returned JSON using tf_free.
///
/// # Safety
/// The request must be null or a readable, NUL-terminated byte string for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tf_identity(json: *const c_char) -> *mut c_char {
    // SAFETY: the host keeps its NUL-terminated buffer alive through this call.
    let request = (!json.is_null()).then(|| unsafe { CStr::from_ptr(json) });
    response(request, prepare_key)
}

/// Native-only account command. The host supplies the database path and
/// storage key and consumes browser URLs and recovery codes before replying.
///
/// # Safety
/// Pass null or a readable, NUL-terminated UTF-8 request for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tf_sync(json: *const c_char) -> *mut c_char {
    // SAFETY: the host keeps its NUL-terminated buffer alive through this call.
    let request = (!json.is_null()).then(|| unsafe { CStr::from_ptr(json) });
    response(request, synchronize)
}

/// # Safety
/// Pass null or a pointer returned by tf_request, tf_sync or tf_identity exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tf_free(json: *mut c_char) {
    if !json.is_null() {
        // SAFETY: ownership of this allocation is returned to Rust by the host.
        unsafe { CString::from_raw(json) }
            .into_bytes_with_nul()
            .zeroize();
    }
}

#[cfg(target_os = "android")]
fn jni_response(
    mut env: jni::JNIEnv,
    json: jni::objects::JString,
    handle: Handler,
) -> jni::sys::jstring {
    let response = match env.get_string(&json) {
        Ok(text) => {
            let text = Zeroizing::new(String::from(text));
            Zeroizing::new(handle(text.as_bytes()))
        }
        Err(_) => return std::ptr::null_mut(),
    };
    env.new_string(response.as_str())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_termferry_mobile_MainActivity_request(
    env: jni::JNIEnv,
    _class: jni::objects::JClass,
    json: jni::objects::JString,
) -> jni::sys::jstring {
    jni_response(env, json, dispatch)
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_termferry_mobile_MainActivity_identity(
    env: jni::JNIEnv,
    _class: jni::objects::JClass,
    json: jni::objects::JString,
) -> jni::sys::jstring {
    jni_response(env, json, prepare_key)
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_termferry_mobile_MainActivity_sync(
    env: jni::JNIEnv,
    _class: jni::objects::JClass,
    json: jni::objects::JString,
) -> jni::sys::jstring {
    jni_response(env, json, synchronize)
}
