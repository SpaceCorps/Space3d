//! Image comparison and PNG utilities shared by renderer tests and the app test harness.

pub mod compare;
pub mod image_io;

pub use compare::{CompareOptions, DiffStats, compare_images, diff_image, diff_image_with, ssim};
pub use image_io::{ImageIoError, decode_png, encode_png, load_png, save_png};
