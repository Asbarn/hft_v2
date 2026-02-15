/// API credentials loaded from environment variables.
///
/// Credentials are optional in Phase 1 (only needed for future authenticated REST calls).
/// Missing `.env` file does not crash the application.
#[derive(Debug, Clone)]
pub struct Credentials {
    pub api_key: Option<String>,
    pub api_secret: Option<String>,
}

impl Credentials {
    /// Load credentials from environment variables (and .env file via dotenvy).
    ///
    /// Calls `dotenvy::dotenv().ok()` to load `.env` if present (ignores missing file).
    /// Reads `BYBIT_API_KEY` and `BYBIT_API_SECRET` from the environment.
    pub fn load() -> Self {
        // Load .env file if it exists; ignore errors (file may not exist)
        dotenvy::dotenv().ok();

        Credentials {
            api_key: std::env::var("BYBIT_API_KEY").ok(),
            api_secret: std::env::var("BYBIT_API_SECRET").ok(),
        }
    }

    /// Returns true if both api_key and api_secret are present.
    pub fn has_keys(&self) -> bool {
        self.api_key.is_some() && self.api_secret.is_some()
    }
}
