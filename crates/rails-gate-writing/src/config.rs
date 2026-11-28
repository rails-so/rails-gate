use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    #[serde(alias = "error")]
    Block,
    #[serde(alias = "warn", alias = "warning")]
    Review,
    #[serde(alias = "info")]
    Note,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmojiPolicy {
    #[default]
    #[serde(alias = "forbid_in_agent_prose")]
    NoneDefault,
    Allow,
    PreserveUserOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PunctuationLevel {
    #[default]
    Forbid,
    Warn,
    Allow,
}

impl<'de> Deserialize<'de> for PunctuationLevel {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Str(String),
        }

        match Raw::deserialize(deserializer)? {
            Raw::Bool(true) => Ok(Self::Forbid),
            Raw::Bool(false) => Ok(Self::Allow),
            Raw::Str(s) => match s.as_str() {
                "forbid" => Ok(Self::Forbid),
                "warn" => Ok(Self::Warn),
                "allow" => Ok(Self::Allow),
                other => Err(serde::de::Error::custom(format!(
                    "invalid punctuation level '{other}'; expected forbid, warn, allow, or boolean"
                ))),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParenthesesLevel {
    #[default]
    ForbidProse,
    WarnProse,
    Allow,
}

impl<'de> Deserialize<'de> for ParenthesesLevel {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Str(String),
        }

        match Raw::deserialize(deserializer)? {
            Raw::Bool(true) => Ok(Self::ForbidProse),
            Raw::Bool(false) => Ok(Self::Allow),
            Raw::Str(s) => match s.as_str() {
                "forbid_prose" | "forbid" => Ok(Self::ForbidProse),
                "warn_prose" | "warn" => Ok(Self::WarnProse),
                "allow" => Ok(Self::Allow),
                other => Err(serde::de::Error::custom(format!(
                    "invalid parentheses level '{other}'; expected forbid_prose, warn_prose, allow, or boolean"
                ))),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColonLevel {
    #[default]
    MaxOnePerParagraph,
    Allow,
}

impl<'de> Deserialize<'de> for ColonLevel {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Str(String),
        }

        match Raw::deserialize(deserializer)? {
            Raw::Bool(true) => Ok(Self::MaxOnePerParagraph),
            Raw::Bool(false) => Ok(Self::Allow),
            Raw::Str(s) => match s.as_str() {
                "max_one_per_paragraph" => Ok(Self::MaxOnePerParagraph),
                "allow" => Ok(Self::Allow),
                other => Err(serde::de::Error::custom(format!(
                    "invalid colons level '{other}'; expected max_one_per_paragraph, allow, or boolean"
                ))),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PunctuationConfig {
    #[serde(default = "default_punct_forbid", alias = "no_em_dash")]
    pub em_dash: PunctuationLevel,
    #[serde(default = "default_punct_forbid", alias = "no_en_dash")]
    pub en_dash: PunctuationLevel,
    #[serde(default = "default_parens_forbid", alias = "no_prose_parens")]
    pub parentheses: ParenthesesLevel,
    #[serde(default = "default_colons_max_one")]
    pub colons: ColonLevel,
    #[serde(default = "default_punct_forbid", alias = "no_spaced_hyphen_dash")]
    pub spaced_hyphen_dash: PunctuationLevel,
    #[serde(
        default = "default_punct_forbid",
        alias = "no_exclamation_in_deliverables"
    )]
    pub exclamation_in_deliverables: PunctuationLevel,
}

impl Default for PunctuationConfig {
    fn default() -> Self {
        Self {
            em_dash: PunctuationLevel::Forbid,
            en_dash: PunctuationLevel::Forbid,
            parentheses: ParenthesesLevel::ForbidProse,
            colons: ColonLevel::MaxOnePerParagraph,
            spaced_hyphen_dash: PunctuationLevel::Forbid,
            exclamation_in_deliverables: PunctuationLevel::Forbid,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardBan {
    pub id: String,
    pub pattern: String,
    #[serde(default = "default_true")]
    pub regex: bool,
    #[serde(default)]
    pub flags: Option<String>,
    #[serde(default, alias = "fix")]
    pub replacement: Option<String>,
    pub severity: Severity,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub surfaces: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetiredTerm {
    #[serde(alias = "word")]
    pub term: String,
    #[serde(alias = "use")]
    pub replacement: String,
    #[serde(default)]
    pub severity: Option<Severity>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StructuralLevel {
    #[default]
    #[serde(alias = "block")]
    Error,
    #[serde(alias = "review")]
    Warn,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuralChecksConfig {
    #[serde(default = "default_structural_error")]
    pub raw_ids_in_prose: StructuralLevel,
    #[serde(default = "default_structural_warn")]
    pub retired_glossary_terms: StructuralLevel,
    #[serde(default = "default_structural_error")]
    pub claims_done_on_hold: StructuralLevel,
    #[serde(default = "default_rhythm_min_sentences")]
    pub rhythm_min_sentences: usize,
}

impl Default for StructuralChecksConfig {
    fn default() -> Self {
        Self {
            raw_ids_in_prose: StructuralLevel::Error,
            retired_glossary_terms: StructuralLevel::Warn,
            claims_done_on_hold: StructuralLevel::Error,
            rhythm_min_sentences: default_rhythm_min_sentences(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitsConfig {
    #[serde(default)]
    pub section_words_warn: Option<usize>,
    #[serde(default)]
    pub doc_words_warn: Option<usize>,
    #[serde(default)]
    pub section_words_block: Option<usize>,
    #[serde(default)]
    pub doc_words_block: Option<usize>,
    #[serde(default)]
    pub question_chars_warn: Option<usize>,
    #[serde(default)]
    pub question_why_words_warn: Option<usize>,
    #[serde(default)]
    pub max_lines_default: Option<usize>,
    #[serde(default)]
    pub forbid_inbox_cta: Option<bool>,
    #[serde(default)]
    pub pangram_min_words: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceConfig {
    #[serde(default)]
    pub max_section_words_warn: Option<usize>,
    #[serde(default)]
    pub max_section_words_block: Option<usize>,
    #[serde(default)]
    pub max_doc_words_warn: Option<usize>,
    #[serde(default)]
    pub max_doc_words_block: Option<usize>,
    #[serde(default)]
    pub max_question_chars: Option<usize>,
    #[serde(default)]
    pub max_why_words: Option<usize>,
    #[serde(default)]
    pub deliverable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecksConfig {
    #[serde(default = "default_version", alias = "version")]
    pub checks_format: u32,
    #[serde(default)]
    pub compile_hash: Option<String>,
    #[serde(default)]
    pub surface: Option<String>,
    #[serde(default, rename = "as")]
    pub writing_as: Option<String>,
    #[serde(default = "default_locale")]
    pub locale: String,
    #[serde(default)]
    pub emoji_policy: EmojiPolicy,
    #[serde(default)]
    pub punctuation: PunctuationConfig,
    #[serde(default = "default_spelling_forms", alias = "spelling")]
    pub spelling_forms: BTreeMap<String, String>,
    #[serde(default)]
    pub hard_bans: Vec<HardBan>,
    #[serde(default)]
    pub forbid_jargon: Vec<String>,
    #[serde(default)]
    pub retired_terms: Vec<RetiredTerm>,
    #[serde(default)]
    pub structural_checks: StructuralChecksConfig,
    #[serde(default)]
    pub limits: LimitsConfig,
    #[serde(default)]
    pub keep_list: Vec<String>,
    #[serde(default)]
    pub active_model: Option<String>,
    #[serde(default = "default_surfaces")]
    pub surfaces: BTreeMap<String, SurfaceConfig>,
    #[serde(default = "default_raw_id_patterns")]
    pub raw_id_patterns: Vec<String>,
}

impl Default for ChecksConfig {
    fn default() -> Self {
        Self {
            checks_format: default_version(),
            compile_hash: None,
            surface: None,
            writing_as: None,
            locale: default_locale(),
            emoji_policy: EmojiPolicy::default(),
            punctuation: PunctuationConfig::default(),
            spelling_forms: default_spelling_forms(),
            hard_bans: Vec::new(),
            forbid_jargon: Vec::new(),
            retired_terms: Vec::new(),
            structural_checks: StructuralChecksConfig::default(),
            limits: LimitsConfig::default(),
            keep_list: Vec::new(),
            active_model: None,
            surfaces: default_surfaces(),
            raw_id_patterns: default_raw_id_patterns(),
        }
    }
}

impl ChecksConfig {
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }

    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        Self::from_json(raw)
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|err| format!("failed to read checks file {}: {}", path.display(), err))?;
        Self::from_json(&raw)
            .map_err(|err| format!("failed to parse checks JSON {}: {}", path.display(), err))
    }
}

fn default_true() -> bool {
    true
}

fn default_version() -> u32 {
    1
}

fn default_locale() -> String {
    "en-US".to_string()
}

fn default_punct_forbid() -> PunctuationLevel {
    PunctuationLevel::Forbid
}

fn default_parens_forbid() -> ParenthesesLevel {
    ParenthesesLevel::ForbidProse
}

fn default_colons_max_one() -> ColonLevel {
    ColonLevel::MaxOnePerParagraph
}

fn default_structural_error() -> StructuralLevel {
    StructuralLevel::Error
}

fn default_structural_warn() -> StructuralLevel {
    StructuralLevel::Warn
}

fn default_rhythm_min_sentences() -> usize {
    6
}

pub fn default_raw_id_patterns() -> Vec<String> {
    vec![
        r"\buser_[A-Za-z0-9]{4,}\b".to_string(),
        r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b"
            .to_string(),
    ]
}

pub fn default_surfaces() -> BTreeMap<String, SurfaceConfig> {
    let mut map = BTreeMap::new();
    map.insert(
        "desk-docs".to_string(),
        SurfaceConfig {
            max_section_words_warn: Some(120),
            max_section_words_block: Some(400),
            max_doc_words_warn: Some(600),
            max_doc_words_block: Some(2000),
            max_question_chars: Some(120),
            max_why_words: Some(25),
            deliverable: Some(true),
        },
    );
    map.insert(
        "investor".to_string(),
        SurfaceConfig {
            deliverable: Some(true),
            ..SurfaceConfig::default()
        },
    );
    map.insert(
        "landing".to_string(),
        SurfaceConfig {
            deliverable: Some(true),
            ..SurfaceConfig::default()
        },
    );
    map.insert(
        "messages".to_string(),
        SurfaceConfig {
            deliverable: Some(false),
            ..SurfaceConfig::default()
        },
    );
    map.insert(
        "social".to_string(),
        SurfaceConfig {
            deliverable: Some(false),
            ..SurfaceConfig::default()
        },
    );
    map.insert(
        "agent-docs".to_string(),
        SurfaceConfig {
            deliverable: Some(false),
            ..SurfaceConfig::default()
        },
    );
    map
}

/// Built-in British -> American spelling table seeded with all `FORMS` from `doc_spelling.py`.
pub fn default_spelling_forms() -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();

    for british in [
        "colour",
        "favour",
        "behaviour",
        "honour",
        "labour",
        "neighbour",
    ] {
        let american = format!("{}r", &british[..british.len() - 2]);
        for tail in ["", "s", "ed", "ing", "able"] {
            found.insert(format!("{british}{tail}"), format!("{american}{tail}"));
        }
    }
    for (b, a) in [
        ("favourite", "favorite"),
        ("favourites", "favorites"),
        ("neighbourhood", "neighborhood"),
        ("neighbourhoods", "neighborhoods"),
    ] {
        found.insert(b.to_string(), a.to_string());
    }

    for british in [
        "organise",
        "realise",
        "recognise",
        "prioritise",
        "summarise",
    ] {
        let root = &british[..british.len() - 3];
        for (tail, kept) in [
            ("ise", "ize"),
            ("ised", "ized"),
            ("ises", "izes"),
            ("ising", "izing"),
            ("isation", "ization"),
            ("isations", "izations"),
        ] {
            found.insert(format!("{root}{tail}"), format!("{root}{kept}"));
        }
    }
    for (b, a) in [
        ("analyse", "analyze"),
        ("analysed", "analyzed"),
        ("analysing", "analyzing"),
    ] {
        found.insert(b.to_string(), a.to_string());
    }

    for british in ["centre", "metre", "theatre"] {
        let american = format!("{}er", &british[..british.len() - 2]);
        found.insert(british.to_string(), american.clone());
        found.insert(format!("{british}s"), format!("{american}s"));
    }
    found.insert("centred".to_string(), "centered".to_string());
    found.insert("centring".to_string(), "centering".to_string());

    for root in ["travel", "cancel", "model", "label"] {
        for tail in ["led", "ling", "ler", "lers"] {
            found.insert(format!("{root}{tail}"), format!("{root}{}", &tail[1..]));
        }
    }

    for (british, american) in [
        ("catalogue", "catalog"),
        ("licence", "license"),
        ("defence", "defense"),
    ] {
        found.insert(british.to_string(), american.to_string());
        found.insert(format!("{british}s"), format!("{american}s"));
    }

    for (b, a) in [
        ("grey", "gray"),
        ("greys", "grays"),
        ("greyed", "grayed"),
        ("greying", "graying"),
        ("greyish", "grayish"),
    ] {
        found.insert(b.to_string(), a.to_string());
    }

    found
}
