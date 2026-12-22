//! Unified Win32 system error definitions for `lumapane-win32`.

use lumapane_core::{CoreError, HwndId, IpcError};
use serde_json::json;
use thiserror::Error;

/// Unified error type returned by `lumapane-win32` operations.
#[derive(Debug, Error)]
pub enum Win32Error {
    /// Target window handle is null, closed, or no longer valid.
    #[error("目标窗口句柄无效或已关闭（HWND: {0}）")]
    InvalidWindow(HwndId),

    /// Operation was blocked by Windows UIPI or insufficient privilege level.
    #[error("执行“{action}”时权限不足（可能目标窗口以管理员身份运行）：{detail}")]
    AccessDenied {
        /// Short name of the blocked Win32 action.
        action: &'static str,
        /// Human-readable Chinese diagnostic or recovery hint.
        detail: String,
    },

    /// User cancelled or closed the interactive Windows UAC elevation prompt.
    #[error("已取消管理员权限授权，当前继续以普通权限运行")]
    UacCancelled,

    /// Direct Windows API call returned an error code or HRESULT.
    #[error("调用 Windows API（{context}）失败：{source}")]
    WinApi {
        /// API function or operation label for diagnostics.
        context: &'static str,
        /// Underlying `windows` crate error.
        #[source]
        source: windows::core::Error,
    },

    /// Propagated pure domain or persistence error from `lumapane-core`.
    #[error(transparent)]
    Core(#[from] CoreError),
}

impl Win32Error {
    /// Converts this Win32 error into a structured [`IpcError`] envelope with user-facing Chinese messages.
    #[must_use]
    pub fn to_ipc_error(&self) -> IpcError {
        match self {
            Self::UacCancelled => IpcError::new("UAC_CANCELLED", self.to_string()),
            Self::AccessDenied { action, detail } => {
                IpcError::new("UIPI_ACCESS_DENIED", self.to_string())
                    .with_details(json!({ "action": action, "detail": detail }))
            }
            Self::InvalidWindow(hwnd) => IpcError::new("INVALID_WINDOW", self.to_string())
                .with_details(json!({ "hwnd": hwnd.as_i64() })),
            Self::WinApi { context, source } => IpcError::new("WIN32_API_ERROR", self.to_string())
                .with_details(json!({
                    "context": context,
                    "hresult": format!("0x{:08X}", source.code().0 as u32),
                })),
            Self::Core(core_err) => match core_err {
                CoreError::Validation { field, message } => {
                    IpcError::new("VALIDATION_ERROR", message.clone())
                        .with_details(json!({ "field": field }))
                }
                CoreError::Io(io_err) => {
                    IpcError::new("IO_ERROR", format!("配置文件读写失败：{io_err}"))
                }
                CoreError::Json(json_err) => IpcError::new(
                    "JSON_ERROR",
                    format!("JSON 配置解析或序列化失败：{json_err}"),
                ),
            },
        }
    }
}

impl From<Win32Error> for IpcError {
    fn from(err: Win32Error) -> Self {
        match err {
            Win32Error::Core(core_err) => Self::from(core_err),
            other => other.to_ipc_error(),
        }
    }
}

/// Convenience result alias for `lumapane-win32`.
pub type Win32Result<T> = Result<T, Win32Error>;
