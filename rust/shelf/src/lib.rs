#[cfg(any(windows, test))]
mod avoidance;
mod image;
mod store;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod win;

pub use image::{Annotation, Editor, Image, Point, RasterizeText, Region};
pub use store::{Card, Discarded, Shelf, rope_height, swing_offset};
#[cfg(windows)]
pub use win::{
    ShelfHandle, ShelfOptions, ShelfSources, Shortcut, TOP_SURFACE, capture_region, reserve_top_surface, reserve_top_surface_at, start,
};
#[cfg(windows)]
pub use win::file_drag;
