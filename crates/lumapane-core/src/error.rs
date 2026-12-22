//! Error types for pure domain validation and configuration persistence.

use thiserror::Error;

/// Unified error type returned by `lumapane-core` domain operations.
#[derive(Debug, Error)]
pub enum CoreError {
    /// A configuration field failed semantic validation.
    #[error("配置字段 `{field}` 无效：{message}")]
    Validation {
        /// Dot-delimited camelCase field path (e.g. `topmost.borderColor`).
        field: &'static str,
        /// User-readable Chinese explanation of why validation failed.
        message: String,
    },

    /// Filesystem read, write, sync, or atomic rename failure.
    #[error("配置文件读写失败：{0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization or deserialization failure.
    #[error("JSON 配置解析或序列化失败：{0}")]
    Json(#[from] serde_json::Error),
}

/// Convenience result alias for `lumapane-core`.
pub type CoreResult<T> = Result<T, CoreError>;
