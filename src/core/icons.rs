use std::path::Path;
use crate::core::theme::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelIcon {
    Expand,
    Collapse,
    Copy,
    Copied,
    History,
    Delete,
    Search,
    Theme,
}

pub const ICON_SIZE: usize = 16;

pub fn rasterize_icon_rgba(_icon: PixelIcon, _primary: Rgb, _outline: Rgb, _accent: Rgb) -> [u8; 16 * 16 * 4] {
    unimplemented!()
}

pub fn write_app_icon_png(_path: &Path, _size: u32) -> std::io::Result<()> {
    unimplemented!()
}
