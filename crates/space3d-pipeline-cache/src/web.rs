//! The browser keeps compiled pipelines by itself and offers no cache to programs.

use std::path::Path;

/// None in the browser.
pub fn of(_: &wgpu::Device) -> Option<wgpu::PipelineCache> {
    None
}

/// There is never one in the browser.
pub enum CacheFile {}

impl CacheFile {
    pub fn open(_: &wgpu::Device, _: &wgpu::AdapterInfo, _: &Path) -> Option<Self> {
        None
    }

    pub fn loaded(&self) -> usize {
        match *self {}
    }

    pub fn path(&self) -> &Path {
        match *self {}
    }

    pub fn tick(&mut self, _busy: bool) {
        match *self {}
    }

    pub fn save(&self) -> std::io::Result<bool> {
        match *self {}
    }
}
