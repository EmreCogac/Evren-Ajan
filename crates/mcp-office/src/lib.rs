//! Office document tools: Excel, OpenDocument, Word and PDF.
//!
//! Readers and writers work on bytes and never touch the file system or the
//! network. The caller reads and writes files through the workspace boundary,
//! asks for approval and keeps the undo snapshot. Every file passes
//! [`limits::inspect`] before a parser sees it.

#![forbid(unsafe_code)]

pub mod create;
pub mod excel;
pub mod limits;
pub mod ods;
pub mod pdf;
pub mod server;
mod tools;
pub mod word;
