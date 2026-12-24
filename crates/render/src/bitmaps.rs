//! GPU bitmap cache: CPU `Image`s uploaded once per D2D device and reused across frames.

use crate::backdrop::Image;
use std::cell::Cell;
use std::collections::HashMap;
use windows_canvas::{Bitmap, DrawingSession};
use windows_core::Result;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BitmapCacheStats {
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub clears: u64,
    pub glass_wallpaper_uploads: u64,
}

#[derive(Default)]
pub struct BitmapCache {
    map: HashMap<String, Bitmap>,
    pub(crate) glass_wallpaper: crate::gpu_glass::WallpaperCache,
    hits: Cell<u64>,
    misses: Cell<u64>,
    clears: u64,
}

impl BitmapCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<Bitmap> {
        match self.map.get(key) {
            Some(b) => {
                self.hits.set(self.hits.get() + 1);
                Some(b.clone())
            }
            None => {
                self.misses.set(self.misses.get() + 1);
                None
            }
        }
    }

    /// Returns the cached bitmap for `key`, uploading `image` on first use.
    pub fn get_or_upload(
        &mut self,
        session: &DrawingSession<'_>,
        key: &str,
        image: &Image,
    ) -> Result<Bitmap> {
        if let Some(b) = self.map.get(key) {
            self.hits.set(self.hits.get() + 1);
            return Ok(b.clone());
        }
        self.misses.set(self.misses.get() + 1);
        let bitmap = session.create_bitmap(&image.bgra, image.width, image.height)?;
        self.map.insert(key.to_string(), bitmap.clone());
        Ok(bitmap)
    }

    /// Drops every bitmap whose key starts with `prefix` (an icon key at any size / variant).
    pub fn remove_prefix(&mut self, prefix: &str) {
        self.map.retain(|k, _| !k.starts_with(prefix));
    }

    pub fn remove(&mut self, key: &str) {
        self.map.remove(key);
    }

    /// Drops everything (e.g. after device loss).
    pub fn clear(&mut self) {
        self.map.clear();
        self.glass_wallpaper.clear();
        self.clears += 1;
    }

    pub fn stats(&self) -> BitmapCacheStats {
        BitmapCacheStats {
            entries: self.map.len(),
            hits: self.hits.get(),
            misses: self.misses.get(),
            clears: self.clears,
            glass_wallpaper_uploads: self.glass_wallpaper.uploads,
        }
    }

    pub fn glass_wallpaper_uploads(&self) -> u64 {
        self.glass_wallpaper.uploads
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
}
