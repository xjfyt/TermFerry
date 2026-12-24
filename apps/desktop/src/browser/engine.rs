//! Desktop-only browser engine. SSH transport stays independent of the UI.
#[cfg(any(target_os = "macos", windows))]
pub mod native;
pub mod route;

pub enum Navigation {
    Back,
    Forward,
    Refresh,
    Load(url::Url),
}
