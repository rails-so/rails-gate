use serde::{Deserialize, Serialize};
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
    #[serde(alias = "none_default", alias = "preserve_user_only")]
    ForbidInAgentProse,
    Allow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PunctuationConfig {
    #[serde(default = "default_true")]
    pub no_em_dash: bool,
    #[serde(default = "default_true")]
    pub no_en_dash: bool,
    #[serde(default = "default_true")]
    pub no_exclamation_in_deliverables: bool,
    #[serde(default = "default_true")]
    pub no_prose_parens: bool,
}

impl Default for PunctuationConfig {
    fn default() -> Self {
        Self {
            no_em_dash: true,
            no_en_dash: true,
            no_exclamation_in_deliverables: true,
            no_prose_parens: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardBan {
    pub id: String,
    pub pattern: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub flags: Option<String>,
    #[serde(default, alias = "fix")]
    pub replacement: Option<String>,
    pub severity: Severity,
    #[serde(default)]
    pub surfaces: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetiredTerm {
    pub word: String,
    #[serde(rename = "use")]
    pub use_term: String,
    #[serde(default)]
    pub severity: Option<Severity>,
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
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub compile_hash: Option<String>,
    #[serde(default = "default_locale")]
    pub locale: String,
    #[serde(default = "default_spelling_forms")]
    pub spelling: BTreeMap<String, String>,
    #[serde(default)]
    pub punctuation: PunctuationConfig,
    #[serde(default)]
    pub emoji_policy: EmojiPolicy,
    #[serde(default)]
    pub hard_bans: Vec<HardBan>,
    #[serde(default)]
    pub retired_terms: Vec<RetiredTerm>,
    #[serde(default = "default_surfaces")]
    pub surfaces: BTreeMap<String, SurfaceConfig>,
    #[serde(default = "default_raw_id_patterns")]
    pub raw_id_patterns: Vec<String>,
}

impl Default for ChecksConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
            compile_hash: None,
            locale: default_locale(),
            spelling: default_spelling_forms(),
            punctuation: PunctuationConfig::default(),
            emoji_policy: EmojiPolicy::default(),
            hard_bans: Vec::new(),
            retired_terms: Vec::new(),
            surfaces: default_surfaces(),
            raw_id_patterns: default_raw_id_patterns(),
        }
    }
}

impl ChecksConfig {
    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|err| format!("failed to read checks file {}: {}", path.display(), err))?;
        Self::from_json_str(&raw)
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

    for british in ["colour", "favour", "behaviour", "honour", "labour", "neighbour"] {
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

    for british in ["organise", "realise", "recognise", "prioritise", "summarise"] {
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
