#![forbid(unsafe_code)]

pub mod auth;
pub mod chat;
pub mod client;
pub mod error;
pub mod escape;
pub mod keystore;
pub mod messages;
pub mod models;
pub mod ocr;
pub mod quota;
pub mod retry;
mod sse;
pub mod terms;
pub mod tool_calls;
mod transport;
