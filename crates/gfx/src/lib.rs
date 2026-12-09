//! Software renderer and boot menu UI.
//!
//! Everything that runs per frame uses integer math: the x86_64 UEFI target is
//! soft-float, so floats are reserved for per-frame scalars (springs, easing)
//! and one-off work such as glyph rasterization and mask generation.

#![no_std]

extern crate alloc;

pub mod anim;
pub mod background;
pub mod canvas;
pub mod catalog;
pub mod color;
pub mod geom;
pub mod icons;
pub mod image;
pub mod mask;
pub mod text;
pub mod ui;

pub use canvas::Canvas;
pub use geom::Rect;
