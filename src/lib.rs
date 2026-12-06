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
pub mod duplicates;
pub mod equalizer;
pub mod error;
#[cfg(feature = "gui")]
pub mod gui;
pub mod lyrics;
pub mod mixes;
pub mod release_radar;
pub mod rediscover;
pub mod history;
pub mod spotify_site;
pub mod stats;
pub mod models;
pub mod playlist_sort;
pub mod queue_playlist;
pub mod smart;
pub mod shuffle;
pub mod mosaic;
pub mod plugins;
pub mod webplayer;
pub mod tui;
pub mod updater;

pub use auth::{Session, SessionStore};
pub use client::Client;
pub use error::{Error, Result};
pub use models::{PlayTarget, RepeatMode, SearchType};
