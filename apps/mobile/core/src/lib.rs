//! Native request and event bridge for the TermFerry mobile hosts.
use std::ffi::{CStr, CString, c_char};
#[cfg(target_os = "android")]
use zeroize::Zeroizing;

mod bridge;
mod files;
mod session;
mod transfer;

const FAILURE: &str = r#"{"ok":false,"error":"invalid"}"#;

fn dispatch(request: &[u8]) -> String {
    match std::panic::catch_unwind(|| bridge::submit(request)) {
        Ok(Ok(response)) => response,
        Ok(Err(code)) => serde_json::json!({"ok":false, "error":code}).to_string(),
        Err(_) => FAILURE.into(),
    }
}

/// Submit a single UTF-8 JSON command. Free the returned JSON using tf_free.
///
/// # Safety
/// The request must be null or a readable, NUL-terminated byte string for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tf_request(json: *const c_char) -> *mut c_char {
    if json.is_null() {
        return CString::new(FAILURE).unwrap().into_raw();
    }
    // SAFETY: the host keeps its NUL-terminated buffer alive through this call.
    let request = unsafe { CStr::from_ptr(json) };
    CString::new(dispatch(request.to_bytes()))
        .unwrap()
        .into_raw()
}

/// # Safety
/// Pass null or an unmodified pointer returned by tf_request exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tf_free(json: *mut c_char) {
    if !json.is_null() {
        // SAFETY: ownership of this allocation is returned to Rust by the host.
        drop(unsafe { CString::from_raw(json) });
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_termferry_mobile_MainActivity_request(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    json: jni::objects::JString,
) -> jni::sys::jstring {
    let response = match env.get_string(&json) {
        Ok(text) => {
            let text = Zeroizing::new(String::from(text));
            dispatch(text.as_bytes())
        }
        Err(_) => return std::ptr::null_mut(),
    };
    env.new_string(response)
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}
