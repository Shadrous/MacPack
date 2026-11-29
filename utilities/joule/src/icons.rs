//! Main-thread caches of rasterised app icons and SF Symbols.

use crate::macos;
use gpui::{Image, ImageFormat};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

type Cache<K> = RefCell<HashMap<K, Option<Arc<Image>>>>;

thread_local! {
    static APPS: Cache<String> = RefCell::new(HashMap::new());
    static SYMBOLS: Cache<(&'static str, u32)> = RefCell::new(HashMap::new());
}

/// Icon of an `.app` bundle, rendered once at 64 px.
pub fn app(bundle: &Path) -> Option<Arc<Image>> {
    let key = bundle.to_string_lossy().into_owned();
    APPS.with(|c| {
        c.borrow_mut()
            .entry(key)
            .or_insert_with_key(|k| {
                macos::app_icon_png(k, 64).map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)))
            })
            .clone()
    })
}

/// An SF Symbol tinted with `rgb` (0xRRGGBB), rendered once at 48 px.
pub fn symbol(name: &'static str, rgb: u32) -> Option<Arc<Image>> {
    SYMBOLS.with(|c| {
        c.borrow_mut()
            .entry((name, rgb))
            .or_insert_with(|| {
                let color = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
                macos::symbol_png(name, 48, color).map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)))
            })
            .clone()
    })
}

/// Drop icons for apps that are no longer listed, keeping memory flat.
pub fn retain_apps(keep: impl Fn(&str) -> bool) {
    APPS.with(|c| c.borrow_mut().retain(|k, _| keep(k)));
}
