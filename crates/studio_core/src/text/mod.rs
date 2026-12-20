//! Text post-processing and transliteration utilities.

pub mod translit;

pub use translit::{contains_devanagari, devanagari_to_roman};

