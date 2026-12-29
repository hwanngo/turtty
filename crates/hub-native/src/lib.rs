//! The direct hub: `hub-core` on SQLite, served by this process together with the web app.

mod connections;
mod database;
mod http;
mod push;
mod rooms;
mod server;

pub use axum::http::HeaderName;
pub use database::{OpenError, Sqlite};
pub use rooms::Rooms;
pub use server::{Config, ServeError, Server, Tls};
