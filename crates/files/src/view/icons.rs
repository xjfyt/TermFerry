//! Keep paths and file contents out of system icon lookups. GPUI requests
//! only visible types and resolves the platform icon off the UI thread.
use super::*;
use std::{cell::RefCell, sync::Arc};

pub(super) fn folder(edge: f32) -> AnyElement {
    svg().data(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><path d="M1 2.7Q1 1.5 2.3 1.5h5.2L10 4h7.6Q19 4 19 5.4v12Q19 18.5 17.6 18.5H2.3Q1 18.5 1 17.3Z"/></svg>"#)
        .size(px(edge)).text_color(rgb(0x74cff7)).flex_shrink_0().into_any_element()
}

pub(super) fn extension(name: &str) -> Option<String> {
    let ext = Path::new(name).extension()?.to_str()?;
    ((1..=24).contains(&ext.len())
        && ext
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then(|| ext.to_ascii_lowercase())
}

struct SystemIcon;
impl Asset for SystemIcon {
    type Source = String;
    type Output = Option<Arc<Image>>;

    // The asset future must be 'static and cannot capture the App borrow.
    #[allow(clippy::manual_async_fn)]
    fn load(ext: String, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { lookup(&ext).map(Arc::new) }
    }
}

thread_local! {
    static RECENT: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
}

pub(super) fn entry(name: &str, kind: Kind, w: &mut Window, cx: &mut App) -> AnyElement {
    match kind {
        Kind::Dir => folder(20.),
        Kind::Link => tinted(I::ExternalLink, MUTED, 20.),
        Kind::Other => tinted(I::Ban, MUTED, 20.),
        Kind::File => {
            if let Some(ext) = extension(name) {
                RECENT.with_borrow_mut(|keys| {
                    if let Some(index) = keys.iter().position(|k| k == &ext) {
                        keys.remove(index);
                    } else if keys.len() >= 256
                        && let Some(old) = keys.pop_front()
                    {
                        if let Some(Some(image)) = w.get_asset::<SystemIcon>(&old, cx) {
                            image.remove_asset(cx);
                        }
                        cx.remove_asset::<SystemIcon>(&old);
                    }
                    keys.push_back(ext.clone());
                });
                if let Some(Some(image)) = w.use_asset::<SystemIcon>(&ext, cx) {
                    return img(image).size(px(20.)).flex_shrink_0().into_any_element();
                }
            }
            tinted(I::File, BLUE, 20.)
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
fn lookup(ext: &str) -> Option<Image> {
    unsafe extern "C" {
        fn tf_extension_icon(ext: *const std::ffi::c_char, out: *mut u8, capacity: usize) -> usize;
    }
    let ext = std::ffi::CString::new(ext).ok()?;
    let mut data = vec![0; 32768];
    // SAFETY: the native functions check capacity before copying, retain no
    // pointers and receive a NUL-terminated, bounded ASCII suffix.
    let len = unsafe { tf_extension_icon(ext.as_ptr(), data.as_mut_ptr(), data.len()) };
    if len == 0 || len > data.len() {
        return None;
    }
    data.truncate(len);
    let format = if cfg!(windows) {
        ImageFormat::Bmp
    } else {
        ImageFormat::Png
    };
    Some(Image::from_bytes(format, data))
}

#[cfg(any(target_os = "linux", test))]
fn mime_map(globs: &str) -> std::collections::HashMap<String, String> {
    let mut types = std::collections::HashMap::new();
    for line in globs.lines() {
        let mut fields = line.split(':');
        if let (Some(weight), Some(mime), Some(pattern)) =
            (fields.next(), fields.next(), fields.next())
            && let Ok(weight) = weight.parse::<u16>()
            && mime.contains('/')
            && let Some(ext) = pattern.strip_prefix("*.")
        {
            let v = types
                .entry(ext.to_ascii_lowercase())
                .or_insert((weight, mime));
            if weight > v.0 {
                *v = (weight, mime);
            }
        }
    }
    types
        .into_iter()
        .map(|(k, (_, mime))| (k, mime.to_owned()))
        .collect()
}

#[cfg(target_os = "linux")]
fn lookup(ext: &str) -> Option<Image> {
    use std::{collections::HashMap, fs, sync::OnceLock};
    static TYPES: OnceLock<HashMap<String, String>> = OnceLock::new();
    let mime = TYPES
        .get_or_init(|| mime_map(&fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default()))
        .get(ext)?;
    let (family, _) = mime.split_once('/')?;
    for key in [mime.replace('/', "-"), format!("{family}-x-generic")] {
        for theme in ["Adwaita", "hicolor", "breeze"] {
            for size in ["48x48", "32x32", "scalable", "64x64", "24x24", "32"] {
                for (suffix, format) in [("png", ImageFormat::Png), ("svg", ImageFormat::Svg)] {
                    let path = format!("/usr/share/icons/{theme}/{size}/mimetypes/{key}.{suffix}");
                    if let Ok(data) = fs::read(path) {
                        return Some(Image::from_bytes(format, data));
                    }
                }
            }
        }
    }
    None
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn lookup(_: &str) -> Option<Image> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn only_bounded_suffixes_reach_platform_lookups() {
        assert_eq!(extension("档案.tar.GZ").as_deref(), Some("gz"));
        for name in [
            ".env",
            "no_suffix",
            "x.",
            "x.not a type",
            "v.abcdefghijklmnopqrstuvwxyz",
            "demo.bad:stream",
        ] {
            assert_eq!(extension(name), None);
        }
    }

    #[::core::prelude::v1::test]
    fn uses_highest_weight_mime_for_simple_suffixes() {
        let m = mime_map("# sample\n50:text/plain:*.txt\n80:text/csv:*.CSV\n40:text/plain:*.csv");
        assert_eq!(m["csv"], "text/csv");
        assert_eq!(m["txt"], "text/plain");
    }
}
