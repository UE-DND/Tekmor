use crate::l10n;
use crate::project::FlashMethod;
use std::time::Duration;

/// Language-independent error category used by CLI exit codes and structured envelopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    ToolFailed,
    Io,
    InvalidArgs,
    InvalidConfig,
    MissingBinaryAddress,
    DeviceNotFound,
    DeviceAmbiguous,
    ToolMissing,
    ConfirmRequired,
    PortBusy,
    ToolchainBusy,
    TargetChanged,
    FlashUnverified,
    ResetUnconfirmed,
    Timeout,
    Cancelled,
}

impl ErrorCode {
    /// Returns the stable schema v1 string identifier for this error code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ToolFailed => "tool_failed",
            Self::Io => "io",
            Self::InvalidArgs => "invalid_args",
            Self::InvalidConfig => "invalid_config",
            Self::MissingBinaryAddress => "missing_bin_address",
            Self::DeviceNotFound => "device_not_found",
            Self::DeviceAmbiguous => "device_ambiguous",
            Self::ToolMissing => "tools_missing",
            Self::ConfirmRequired => "confirm_required",
            Self::PortBusy => "port_busy",
            Self::ToolchainBusy => "toolchain_busy",
            Self::TargetChanged => "target_changed",
            Self::FlashUnverified => "flash_unknown",
            Self::ResetUnconfirmed => "reset_unconfirmed",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Unified error type returned by `ochetos-core` operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OchetosError {
    /// Localized or descriptive user-facing error message.
    #[error("{0}")]
    Message(String),
    /// Localized or descriptive error carrying a stable [`ErrorCode`].
    #[error("{message}")]
    Coded { code: ErrorCode, message: String },
    /// Operation was cancelled cleanly before completion.
    #[error("Operation cancelled.")]
    Cancelled,
    /// Process timed out; optional partial result preserves diagnostic logs.
    #[error("{message}")]
    Timeout {
        message: String,
        result: Option<CommandResult>,
    },
    /// Programming or reset failure preserving verified progress state.
    #[error("{message}")]
    Flash {
        message: String,
        progress: FlashProgress,
    },
    /// Underlying I/O error with context.
    #[error("{0}")]
    Io(String),
}

impl OchetosError {
    pub fn msg(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    #[must_use]
    pub fn tr(key: &str) -> Self {
        Self::Message(l10n::tr(key))
    }

    #[must_use]
    pub fn tr_args(key: &str, args: &[&str]) -> Self {
        Self::Message(l10n::tr_args(key, args))
    }

    pub fn coded_msg(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Coded {
            code,
            message: message.into(),
        }
    }

    #[must_use]
    pub fn coded(code: ErrorCode, key: &str) -> Self {
        Self::Coded {
            code,
            message: l10n::tr(key),
        }
    }

    #[must_use]
    pub fn coded_args(code: ErrorCode, key: &str, args: &[&str]) -> Self {
        Self::Coded {
            code,
            message: l10n::tr_args(key, args),
        }
    }

    /// Returns the stable machine-readable error code for this error.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::Coded { code, .. } => *code,
            Self::Message(_) => ErrorCode::ToolFailed,
            Self::Cancelled => ErrorCode::Cancelled,
            Self::Timeout { .. } => ErrorCode::Timeout,
            Self::Flash { progress, .. } => {
                if matches!(
                    (progress.write, progress.reset),
                    (WriteState::Verified, ResetState::Unconfirmed)
                ) {
                    ErrorCode::ResetUnconfirmed
                } else {
                    ErrorCode::FlashUnverified
                }
            }
            Self::Io(_) => ErrorCode::Io,
        }
    }

    #[must_use]
    pub const fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    #[must_use]
    pub const fn flash_progress(&self) -> Option<FlashProgress> {
        match self {
            Self::Flash { progress, .. } => Some(*progress),
            _ => None,
        }
    }

    #[must_use]
    pub fn flash_timed_out(progress: FlashProgress) -> Self {
        let key = match (progress.write, progress.reset) {
            (WriteState::Verified, ResetState::Confirmed) => "core.flash.timeoutResetConfirmed",
            (WriteState::Verified, ResetState::Unconfirmed) => "core.flash.timeoutResetUnconfirmed",
            (WriteState::Verified, ResetState::NotAttempted) => "core.flash.timeoutVerified",
            (WriteState::NotStarted, _) => "core.flash.timeoutBeforeWrite",
            (WriteState::Unknown, _) => "core.flash.timeoutWriteUnknown",
        };
        Self::Flash {
            message: l10n::tr(key),
            progress,
        }
    }
}

impl From<nusb::Error> for OchetosError {
    fn from(err: nusb::Error) -> Self {
        Self::tr_args("core.hardware.usbEnumeration", &[&err.to_string()])
    }
}

impl From<std::io::Error> for OchetosError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

/// Maps `NotFound` to `Ok(None)` while propagating all other I/O errors.
pub(crate) fn ok_if_found<T>(res: std::io::Result<T>) -> Result<Option<T>> {
    match res {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(OchetosError::Io(e.to_string())),
    }
}

/// Convenience result alias for `ochetos-core`.
pub type Result<T> = std::result::Result<T, OchetosError>;

/// Captured output and exit status from [`crate::command_runner::CommandRunner`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandResult {
    pub status: i32,
    pub output: String,
    pub error_output: String,
}

impl CommandResult {
    #[must_use]
    pub const fn succeeded(&self) -> bool {
        self.status == 0
    }

    #[must_use]
    pub fn diagnostic(&self) -> String {
        format!("{}\n{}", self.output, self.error_output)
    }

    pub fn require_success(&self, operation: &str) -> Result<()> {
        if self.succeeded() {
            return Ok(());
        }
        let source = if self.error_output.is_empty() {
            &self.output
        } else {
            &self.error_output
        };
        let lines: Vec<&str> = source.lines().collect();
        let tail_start = lines.len().saturating_sub(3);
        let detail = lines[tail_start..].join("\n");
        if detail.is_empty() {
            Err(OchetosError::tr_args(
                "core.command.failedNoDetail",
                &[operation, &self.status.to_string()],
            ))
        } else {
            Err(OchetosError::tr_args(
                "core.command.failedWithDetail",
                &[operation, &self.status.to_string(), &detail],
            ))
        }
    }
}

/// Verification stage reached during a flash write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteState {
    NotStarted,
    Unknown,
    Verified,
}

/// Reset stage reached after a flash write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetState {
    NotAttempted,
    Unconfirmed,
    Confirmed,
}

/// Granular progress snapshot preserved across flash timeouts and failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlashProgress {
    pub write: WriteState,
    pub reset: ResetState,
}

impl FlashProgress {
    #[must_use]
    pub const fn new(write: WriteState, reset: ResetState) -> Self {
        Self { write, reset }
    }
}

/// Computes programming timeouts scaled by method and image size.
#[must_use]
pub fn programming_deadline(method: FlashMethod, bytes: usize) -> Duration {
    let secs = match method {
        FlashMethod::Uart => 180.max(90 + 2 * bytes.div_ceil(4096) as u64),
        FlashMethod::Swd | FlashMethod::Dfu => 180 + bytes.div_ceil(65536) as u64,
    };
    Duration::from_secs(secs)
}
