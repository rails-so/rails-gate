pub mod check;
pub mod config;
pub mod hook;
pub mod mask;

pub use check::{evaluate, EvaluateRequest, EvaluateResult, Finding, QuestionInput};
pub use config::{
    default_raw_id_patterns, default_spelling_forms, default_surfaces, ChecksConfig, ColonLevel,
    EmojiPolicy, HardBan, LimitsConfig, ParenthesesLevel, PunctuationConfig, PunctuationLevel,
    RetiredTerm, Severity, StructuralChecksConfig, StructuralLevel, SurfaceConfig,
};
pub use hook::{handle_pre_tool_use, HookOutput, HookSpecificOutput, PreToolUseInput};
pub use mask::{byte_to_utf16, mask_non_prose};
