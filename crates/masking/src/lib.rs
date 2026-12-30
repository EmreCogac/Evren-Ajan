//! Finds personal data in text and replaces it before it reaches a model.
//!
//! Each finder returns the byte ranges of its matches in ascending order,
//! without overlaps and always on `char` boundaries. Finders never log.

#![forbid(unsafe_code)]

use std::ops::Range;

pub mod cut;
pub mod email;
pub mod engine;
pub mod hide;
pub mod iban;
mod known;
pub mod phone;
pub mod tckn;

pub use engine::value_spans;

/// The kinds of personal data that are recognized.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Kind {
    Tckn,
    Iban,
    Phone,
    Email,
}

/// Finds one kind of personal data in a text.
pub type Finder = fn(&str) -> Vec<Range<usize>>;

/// Every finder. Earlier entries win when two matches overlap.
pub const FINDERS: [(Kind, Finder); 4] = [
    (Kind::Email, email::find),
    (Kind::Iban, iban::find),
    (Kind::Tckn, tckn::find),
    (Kind::Phone, phone::find),
];
