//! Unified Win32 system error definitions for `lumapane-win32`.

use lumapane_core::HwndId;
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
    Core(#[from] lumapane_core::CoreError),
}

/// Convenience result alias for `lumapane-win32`.
pub type Win32Result<T> = Result<T, Win32Error>;
