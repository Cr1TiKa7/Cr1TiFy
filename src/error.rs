use std::time::Duration;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("spotify api error {status}: {message}")]
    Api { status: u16, message: String },

    #[error("rate limited, retry after {0:?}")]
    RateLimited(Duration),

    #[error("authentication failed: {0}")]
    Auth(String),

    #[error("{0}")]
    InvalidInput(String),

    #[error("not logged in, run `cr1tify login` first")]
    NotLoggedIn,

    #[error("web player: {0}")]
    Player(String),

    #[error("update: {0}")]
    Update(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("invalid url: {0}")]
    Url(#[from] url::ParseError),
}
