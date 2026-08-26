use std::str::Utf8Error;

/// Stable status codes returned by the Umark C ABI.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UmarkFfiStatus {
    Ok = 0,
    NullInput = 1,
    InvalidLength = 2,
    InvalidUtf8 = 3,
    NullOutPayload = 4,
    NullOutError = 5,
    AliasedOutputs = 6,
    InvalidArgument = 7,
    QuickLookInputTooLarge = 8,
    QuickLookParseError = 9,
    QuickLookRenderError = 10,
    QuickLookSerializationError = 11,
    Panic = 255,
}

impl UmarkFfiStatus {
    #[must_use]
    pub const fn code(self) -> i32 {
        self as i32
    }
}

#[derive(Debug)]
pub(crate) struct FfiError {
    pub(crate) status: UmarkFfiStatus,
    pub(crate) message: String,
}

impl FfiError {
    pub(crate) fn null_input() -> Self {
        Self::new(
            UmarkFfiStatus::NullInput,
            "input_ptr must not be null when input_len is non-zero",
        )
    }

    pub(crate) fn invalid_length(length: usize) -> Self {
        Self::new(
            UmarkFfiStatus::InvalidLength,
            format!("input_len {length} exceeds the maximum supported Rust slice length"),
        )
    }

    pub(crate) fn invalid_utf8(error: Utf8Error) -> Self {
        let detail = match error.error_len() {
            Some(length) => format!("invalid sequence length {length}"),
            None => "incomplete sequence at end of input".to_owned(),
        };
        Self::new(
            UmarkFfiStatus::InvalidUtf8,
            format!(
                "input is not valid UTF-8 at byte {} ({detail})",
                error.valid_up_to()
            ),
        )
    }

    pub(crate) fn quicklook_input_too_large(length: usize, maximum: usize) -> Self {
        Self::new(
            UmarkFfiStatus::QuickLookInputTooLarge,
            format!("markdown_len {length} exceeds the Quick Look input limit of {maximum} bytes"),
        )
    }

    pub(crate) fn invalid_document_path(message: &'static str) -> Self {
        Self::new(UmarkFfiStatus::InvalidArgument, message)
    }

    pub(crate) fn null_out_payload() -> Self {
        Self::new(
            UmarkFfiStatus::NullOutPayload,
            "out_payload must not be null",
        )
    }

    pub(crate) fn aliased_outputs() -> Self {
        Self::new(
            UmarkFfiStatus::AliasedOutputs,
            "out_payload and out_error must point to distinct UmarkBuffer values",
        )
    }

    pub(crate) fn new(status: UmarkFfiStatus, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}
