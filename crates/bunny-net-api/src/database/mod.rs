//! Hand-written bunny.net Database (libSQL) API client.
//!
//! Covers the v3 control-plane REST API at `https://api.bunny.net/database`,
//! the v1 endpoints v3 has no replacement for (groups, fork, restore, version
//! listing; see [`v1`]), and a small data-plane convenience (`ping`) against
//! the per-database libSQL HTTP endpoint.
//!
//! # Quick start
//!
//! ```rust,no_run
//! use bunny_net_api::database::{CreateDatabase, DatabaseClient};
//!
//! # #[tokio::main]
//! # async fn main() -> anyhow::Result<()> {
//! let client = DatabaseClient::new("YOUR_API_KEY");
//! let id = client
//!     .create_database(&CreateDatabase::new(
//!         "my-app",
//!         "eu-west-1",
//!         vec!["DE".into()],
//!         vec![],
//!     ))
//!     .await?;
//! let db = client.get_database(&id).await?;
//! println!("{}", db.url);
//! # Ok(())
//! # }
//! ```

pub mod client;
pub mod types;
pub mod v1;

pub use client::DatabaseClient;
pub use types::{
    Authorization, CreateDatabase, Database, GenerateToken, PingResult, UpdateDatabase,
};
