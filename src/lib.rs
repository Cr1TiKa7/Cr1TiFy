//! Cr1TiFy: a small Spotify Web API client.
//!
//! ```no_run
//! # async fn demo() -> cr1tify::Result<()> {
//! use cr1tify::{Client, SearchType};
//!
//! let client = Client::from_default_store()?; // after `cr1tify login`
//! let me = client.me().await?;
//! let results = client.search("daft punk", &[SearchType::Track], 5).await?;
//! # Ok(()) }
//! ```

pub mod auth;
pub mod client;
pub mod error;
#[cfg(feature = "gui")]
pub mod gui;
pub mod models;
#[cfg(feature = "player")]
pub mod player;
pub mod tui;

pub use auth::{Session, SessionStore};
pub use client::Client;
pub use error::{Error, Result};
pub use models::{PlayTarget, RepeatMode, SearchType};
