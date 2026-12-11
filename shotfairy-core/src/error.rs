use thiserror::Error;

/// Error kinds mirror the .NET exceptions thrown by ShotFairy.Core.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum CoreError {
    /// `InvalidDataException`
    #[error("{0}")]
    InvalidData(String),
    /// `ArgumentOutOfRangeException`
    #[error("Specified argument was out of the range of valid values. (Parameter '{param}'){}", message.as_ref().map(|m| format!(" {m}")).unwrap_or_default())]
    ArgumentOutOfRange { param: String, message: Option<String> },
    /// `ArgumentException`
    #[error("{message} (Parameter '{param}')")]
    Argument { param: String, message: String },
    /// `KeyNotFoundException`
    #[error("{0}")]
    KeyNotFound(String),
    /// `InvalidOperationException`
    #[error("{0}")]
    InvalidOperation(String),
}

pub type CoreResult<T> = Result<T, CoreError>;

impl CoreError {
    pub fn invalid_data(message: impl Into<String>) -> Self {
        Self::InvalidData(message.into())
    }

    pub fn out_of_range(param: impl Into<String>) -> Self {
        Self::ArgumentOutOfRange { param: param.into(), message: None }
    }

    pub fn out_of_range_msg(param: impl Into<String>, message: impl Into<String>) -> Self {
        Self::ArgumentOutOfRange { param: param.into(), message: Some(message.into()) }
    }

    pub fn argument(param: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Argument { param: param.into(), message: message.into() }
    }
}
