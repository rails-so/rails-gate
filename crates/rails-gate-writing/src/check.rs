use crate::config::{ChecksConfig, EmojiPolicy, HardBan, Severity, SurfaceConfig};
use crate::mask::{byte_to_utf16, mask_non_prose};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

type RegexCache = Mutex<HashMap<(String, String), Option<Regex>>>;

fn cached_regex(pattern: &str, flags: Option<&str>) -> Option<Regex> {
    static CACHE: OnceLock<RegexCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (pattern.to_string(), flags.unwrap_or("").to_string());
    if let Ok(guard) = cache.lock() {
        if let Some(found) = guard.get(&key) {
            return found.clone();
        }
    }
    let mut builder = RegexBuilder::new(pattern);
    if let Some(f) = flags {
        if f.contains('i') {
            builder.case_insensitive(true);
        }
        if f.contains('m') {
            builder.multi_line(true);
        }
        if f.contains('s') {
            builder.dot_matches_new_line(true);
        }
    }
    let compiled = builder.build().ok();
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, compiled.clone());
    }
    compiled
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuestionInput {
    pub question: String,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EvaluateRequest {
    pub text: String,
    #[serde(default)]
    pub surface: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub questions: Vec<QuestionInput>,
    #[serde(default)]
    pub deliverable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub severity: Severity,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    pub byte_start: usize,
    pub byte_end: usize,
    pub utf16_start: usize,
    pub utf16_end: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluateResult {
    pub ok: bool,
    pub blocked: bool,
    pub elapsed_us: u64,
    pub findings: Vec<Finding>,
}

pub fn evaluate(config: &ChecksConfig, request: &EvaluateRequest) -> EvaluateResult {
    let started = Instant::now();
    let mut findings = Vec::new();

    let surface_name = request.surface.as_deref();
    let surface_cfg = surface_name.and_then(|name| config.surfaces.get(name));
    let is_deliverable = request
        .deliverable
        .or_else(|| surface_cfg.and_then(|s| s.deliverable))
        .unwrap_or(false);
    let check_raw_ids = surface_name != Some("agent-docs");

    // Resolve cached compiled regexes once per evaluate() call.
    let compiled_bans: Vec<(&HardBan, Option<Regex>)> = config
        .hard_bans
        .iter()
        .filter(|ban| ban_applies_to_surface(ban, surface_name))
        .map(|ban| {
            let re = if ban.regex {
                cached_regex(&ban.pattern, ban.flags.as_deref())
            } else {
                None
            };
            (ban, re)
        })
        .collect();

    let compiled_raw_ids: Vec<Regex> = if check_raw_ids {
        config
            .raw_id_patterns
            .iter()
            .filter_map(|pat| cached_regex(pat, None))
            .collect()
    } else {
        Vec::new()
    };

    // 1. Evaluate title if present.
    if let Some(title) = request.title.as_deref() {
        if !title.is_empty() {
            let masked_title = mask_non_prose(title);
            check_prose_chunk(
                config,
                title,
                &masked_title,
                "title",
                is_deliverable,
                &compiled_bans,
                &compiled_raw_ids,
                &mut findings,
            );
        }
    }

    // 2. Evaluate main body text.
    let masked_body = mask_non_prose(&request.text);
    check_prose_chunk(
        config,
        &request.text,
        &masked_body,
        "body",
        is_deliverable,
        &compiled_bans,
        &compiled_raw_ids,
        &mut findings,
    );

    // 3. Surface word caps (doc + sections).
    if let Some(scfg) = surface_cfg {
        check_word_caps(&request.text, &masked_body, scfg, &mut findings);
    }

    // 4. Questions (length caps + prose checks).
    check_questions(
        config,
        &request.questions,
        surface_cfg,
        is_deliverable,
        &compiled_bans,
        &compiled_raw_ids,
        &mut findings,
    );

    let blocked = findings.iter().any(|f| f.severity == Severity::Block);
    let elapsed_us = started.elapsed().as_micros() as u64;

    EvaluateResult {
        ok: !blocked,
        blocked,
        elapsed_us,
        findings,
    }
}

#[allow(clippy::too_many_arguments)]
fn check_prose_chunk(
    config: &ChecksConfig,
    original: &str,
    masked: &str,
    location: &str,
    is_deliverable: bool,
    compiled_bans: &[(&HardBan, Option<Regex>)],
    compiled_raw_ids: &[Regex],
    findings: &mut Vec<Finding>,
) {
    check_spelling(config, original, masked, location, findings);
    check_punctuation(config, original, masked, location, is_deliverable, findings);
    if config.emoji_policy == EmojiPolicy::ForbidInAgentProse {
        check_emoji(original, masked, location, findings);
    }
    check_hard_bans(original, masked, location, compiled_bans, findings);
    check_retired_terms(config, original, masked, location, findings);
    check_raw_ids(original, masked, location, compiled_raw_ids, findings);
}

#[allow(clippy::too_many_arguments)]
fn push_finding(
    findings: &mut Vec<Finding>,
    original: &str,
    byte_start: usize,
    byte_end: usize,
    rule_id: impl Into<String>,
    severity: Severity,
    message: impl Into<String>,
    suggestion: Option<String>,
    location: &str,
) {
    findings.push(Finding {
        rule_id: rule_id.into(),
        severity,
        message: message.into(),
        suggestion,
        byte_start,
        byte_end,
        utf16_start: byte_to_utf16(original, byte_start),
        utf16_end: byte_to_utf16(original, byte_end),
        location: Some(location.to_string()),
    });
}

fn check_spelling(
    config: &ChecksConfig,
    original: &str,
    masked: &str,
    location: &str,
    findings: &mut Vec<Finding>,
) {
    if config.spelling.is_empty() {
        return;
    }
    let bytes = masked.as_bytes();
    let len = bytes.len();
    let mut lower_buf = [0u8; 64];
    let mut i = 0;
    while i < len {
        if bytes[i].is_ascii_alphabetic() {
            let start = i;
            while i < len && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word = &masked[start..i];
            let word_len = i - start;
            let american = if word_len <= lower_buf.len() {
                for (dst, &src) in lower_buf[..word_len].iter_mut().zip(&bytes[start..i]) {
                    *dst = src.to_ascii_lowercase();
                }
                let lower = std::str::from_utf8(&lower_buf[..word_len]).unwrap_or("");
                config.spelling.get(lower)
            } else {
                let lower = word.to_ascii_lowercase();
                config.spelling.get(&lower)
            };
            if let Some(american) = american {
                let cased = match_case(word, american);
                push_finding(
                    findings,
                    original,
                    start,
                    i,
                    "spelling.british",
                    Severity::Block,
                    format!("Use American spelling '{}' instead of '{}'.", cased, word),
                    Some(cased),
                    location,
                );
            }
        } else {
            i += 1;
        }
    }
}

fn match_case(word: &str, replacement: &str) -> String {
    if word.chars().all(|c| c.is_ascii_uppercase()) {
        replacement.to_ascii_uppercase()
    } else if word
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase())
    {
        let mut chars = replacement.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
            None => String::new(),
        }
    } else {
        replacement.to_string()
    }
}

fn check_punctuation(
    config: &ChecksConfig,
    original: &str,
    masked: &str,
    location: &str,
    is_deliverable: bool,
    findings: &mut Vec<Finding>,
) {
    let p = &config.punctuation;
    for (idx, ch) in masked.char_indices() {
        let end = idx + ch.len_utf8();
        match ch {
            '\u{2014}' if p.no_em_dash => {
                push_finding(
                    findings,
                    original,
                    idx,
                    end,
                    "punctuation.em_dash",
                    Severity::Block,
                    "Avoid em dashes in prose.",
                    Some(", ".to_string()),
                    location,
                );
            }
            '\u{2013}' if p.no_en_dash => {
                push_finding(
                    findings,
                    original,
                    idx,
                    end,
                    "punctuation.en_dash",
                    Severity::Block,
                    "Avoid en dashes in prose.",
                    Some("-".to_string()),
                    location,
                );
            }
            '!' if p.no_exclamation_in_deliverables && is_deliverable => {
                // Skip markdown image prefix `![`
                let next_is_bracket = masked.as_bytes().get(end) == Some(&b'[');
                if !next_is_bracket {
                    push_finding(
                        findings,
                        original,
                        idx,
                        end,
                        "punctuation.exclamation",
                        Severity::Block,
                        "Avoid exclamation marks in deliverable prose.",
                        Some(".".to_string()),
                        location,
                    );
                }
            }
            _ => {}
        }
    }

    if p.no_prose_parens {
        check_prose_parens(original, masked, location, findings);
    }
}

fn check_prose_parens(
    original: &str,
    masked: &str,
    location: &str,
    findings: &mut Vec<Finding>,
) {
    // Check line-by-line, skipping markdown table rows (lines starting with `|`).
    let mut line_start = 0;
    for line in masked.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('|') {
            let bytes = line.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'(' {
                    if let Some(rel_close) = line[i + 1..].find(')') {
                        let close = i + 1 + rel_close;
                        let inner = line[i + 1..close].trim();
                        // Flag parenthetical prose containing at least one word (2+ letters),
                        // avoiding short numeric/unit markers like `(1)` or `(a)`.
                        if inner.split_whitespace().any(|tok| {
                            tok.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 2
                        }) {
                            let abs_start = line_start + i;
                            let abs_end = line_start + close + 1;
                            push_finding(
                                findings,
                                original,
                                abs_start,
                                abs_end,
                                "punctuation.prose_parens",
                                Severity::Review,
                                "Avoid parentheses in prose; fold into the sentence or split.",
                                None,
                                location,
                            );
                        }
                        i = close + 1;
                        continue;
                    }
                }
                i += 1;
            }
        }
        line_start += line.len();
    }
}

fn is_emoji_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1F300..=0x1F5FF
            | 0x1F600..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F700..=0x1F77F
            | 0x1F780..=0x1F7FF
            | 0x1F800..=0x1F8FF
            | 0x1F900..=0x1F9FF
            | 0x1FA00..=0x1FAFF
            | 0x2600..=0x27BF
            | 0x231A..=0x231B
            | 0x23E9..=0x23F3
            | 0x23F8..=0x23FA
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
    )
}

fn is_emoji_extender(ch: char) -> bool {
    let cp = ch as u32;
    matches!(cp, 0xFE0F | 0x200D | 0x1F3FB..=0x1F3FF)
}

fn check_emoji(original: &str, masked: &str, location: &str, findings: &mut Vec<Finding>) {
    let mut iter = masked.char_indices().peekable();
    while let Some((start, ch)) = iter.next() {
        if is_emoji_char(ch) {
            let mut end = start + ch.len_utf8();
            while let Some(&(next_idx, next_ch)) = iter.peek() {
                if is_emoji_extender(next_ch) || is_emoji_char(next_ch) {
                    end = next_idx + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
            push_finding(
                findings,
                original,
                start,
                end,
                "emoji.forbid",
                Severity::Block,
                "Remove emoji from agent prose.",
                Some(String::new()),
                location,
            );
        }
    }
}

fn ban_applies_to_surface(ban: &HardBan, surface: Option<&str>) -> bool {
    match &ban.surfaces {
        None => true,
        Some(list) if list.is_empty() => true,
        Some(list) => match surface {
            Some(s) => list.iter().any(|allowed| allowed == s),
            None => false,
        },
    }
}

fn check_hard_bans(
    original: &str,
    masked: &str,
    location: &str,
    compiled_bans: &[(&HardBan, Option<Regex>)],
    findings: &mut Vec<Finding>,
) {
    let masked_lower = if compiled_bans.iter().any(|(b, _)| !b.regex) {
        Some(masked.to_ascii_lowercase())
    } else {
        None
    };

    for (ban, maybe_re) in compiled_bans {
        let rule_id = format!("hard_ban.{}", ban.id);
        if let Some(re) = maybe_re {
            for m in re.find_iter(masked) {
                push_finding(
                    findings,
                    original,
                    m.start(),
                    m.end(),
                    rule_id.clone(),
                    ban.severity,
                    format!("Matched banned pattern '{}' ({}).", m.as_str(), ban.id),
                    ban.replacement.clone(),
                    location,
                );
            }
        } else if !ban.regex && !ban.pattern.is_empty() {
            let needle = ban.pattern.to_ascii_lowercase();
            let hay = masked_lower.as_deref().unwrap_or("");
            let need_left_boundary = needle
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphanumeric());
            let need_right_boundary = needle
                .as_bytes()
                .last()
                .is_some_and(|b| b.is_ascii_alphanumeric());

            for (start, end) in find_ascii_literal_matches(
                hay.as_bytes(),
                needle.as_bytes(),
                need_left_boundary,
                need_right_boundary,
            ) {
                push_finding(
                    findings,
                    original,
                    start,
                    end,
                    rule_id.clone(),
                    ban.severity,
                    format!("Matched banned phrase '{}' ({}).", &original[start..end], ban.id),
                    ban.replacement.clone(),
                    location,
                );
            }
        }
    }
}

fn check_retired_terms(
    config: &ChecksConfig,
    original: &str,
    masked: &str,
    location: &str,
    findings: &mut Vec<Finding>,
) {
    if config.retired_terms.is_empty() {
        return;
    }
    let lower = masked.to_ascii_lowercase();
    let hay = lower.as_bytes();
    for term in &config.retired_terms {
        if term.word.is_empty() {
            continue;
        }
        let needle = term.word.to_ascii_lowercase();
        let severity = term.severity.unwrap_or(Severity::Block);
        for (start, end) in find_ascii_literal_matches(hay, needle.as_bytes(), true, true) {
            push_finding(
                findings,
                original,
                start,
                end,
                "retired_term",
                severity,
                format!(
                    "Retired term '{}'; use '{}' instead.",
                    &original[start..end], term.use_term
                ),
                Some(term.use_term.clone()),
                location,
            );
        }
    }
}

fn find_ascii_literal_matches(
    hay: &[u8],
    needle: &[u8],
    left_boundary: bool,
    right_boundary: bool,
) -> Vec<(usize, usize)> {
    let mut matches = Vec::new();
    if needle.is_empty() || needle.len() > hay.len() {
        return matches;
    }
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if &hay[i..i + needle.len()] == needle {
            let left_ok = !left_boundary
                || i == 0
                || !(hay[i - 1].is_ascii_alphanumeric() || hay[i - 1] == b'_');
            let end = i + needle.len();
            let right_ok = !right_boundary
                || end == hay.len()
                || !(hay[end].is_ascii_alphanumeric() || hay[end] == b'_');
            if left_ok && right_ok {
                matches.push((i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    matches
}

fn check_raw_ids(
    original: &str,
    masked: &str,
    location: &str,
    compiled_raw_ids: &[Regex],
    findings: &mut Vec<Finding>,
) {
    for re in compiled_raw_ids {
        for m in re.find_iter(masked) {
            push_finding(
                findings,
                original,
                m.start(),
                m.end(),
                "raw_id",
                Severity::Block,
                format!("Avoid raw identifier '{}' in person-facing prose.", m.as_str()),
                None,
                location,
            );
        }
    }
}

fn check_word_caps(
    original: &str,
    masked: &str,
    surface_cfg: &SurfaceConfig,
    findings: &mut Vec<Finding>,
) {
    let total_words = count_words(masked);
    if let Some(block_cap) = surface_cfg.max_doc_words_block {
        if total_words > block_cap {
            push_finding(
                findings,
                original,
                0,
                original.len(),
                "surface.doc_words",
                Severity::Block,
                format!(
                    "Document has {} words, exceeding block limit of {}.",
                    total_words, block_cap
                ),
                None,
                "body",
            );
        } else if let Some(warn_cap) = surface_cfg.max_doc_words_warn {
            if total_words > warn_cap {
                push_finding(
                    findings,
                    original,
                    0,
                    original.len(),
                    "surface.doc_words",
                    Severity::Review,
                    format!(
                        "Document has {} words, exceeding warn limit of {}.",
                        total_words, warn_cap
                    ),
                    None,
                    "body",
                );
            }
        }
    } else if let Some(warn_cap) = surface_cfg.max_doc_words_warn {
        if total_words > warn_cap {
            push_finding(
                findings,
                original,
                0,
                original.len(),
                "surface.doc_words",
                Severity::Review,
                format!(
                    "Document has {} words, exceeding warn limit of {}.",
                    total_words, warn_cap
                ),
                None,
                "body",
            );
        }
    }

    if surface_cfg.max_section_words_warn.is_none() && surface_cfg.max_section_words_block.is_none()
    {
        return;
    }

    // Split sections on markdown headings (`^#{1,6}\s+`) in the masked text.
    let mut sections: Vec<(String, usize, usize)> = Vec::new();
    let mut cur_name = "intro".to_string();
    let mut cur_start = 0usize;
    let mut offset = 0usize;

    for line in masked.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if is_md_heading(trimmed) {
            if offset > cur_start {
                sections.push((cur_name.clone(), cur_start, offset));
            }
            cur_name = trimmed
                .trim_start_matches('#')
                .trim()
                .to_string();
            if cur_name.is_empty() {
                cur_name = "section".to_string();
            }
            cur_start = offset;
        }
        offset += line.len();
    }
    if offset > cur_start {
        sections.push((cur_name, cur_start, offset));
    }

    for (name, start, end) in sections {
        let words = count_words(&masked[start..end]);
        let loc = format!("section: {name}");
        if let Some(block_cap) = surface_cfg.max_section_words_block {
            if words > block_cap {
                push_finding(
                    findings,
                    original,
                    start,
                    end,
                    "surface.section_words",
                    Severity::Block,
                    format!(
                        "Section '{}' has {} words, exceeding block limit of {}.",
                        name, words, block_cap
                    ),
                    None,
                    &loc,
                );
                continue;
            }
        }
        if let Some(warn_cap) = surface_cfg.max_section_words_warn {
            if words > warn_cap {
                push_finding(
                    findings,
                    original,
                    start,
                    end,
                    "surface.section_words",
                    Severity::Review,
                    format!(
                        "Section '{}' has {} words, exceeding warn limit of {}.",
                        name, words, warn_cap
                    ),
                    None,
                    &loc,
                );
            }
        }
    }
}

fn is_md_heading(trimmed: &str) -> bool {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    (1..=6).contains(&hashes)
        && trimmed
            .as_bytes()
            .get(hashes)
            .is_some_and(|&b| b == b' ' || b == b'\t')
}

fn count_words(s: &str) -> usize {
    s.split_whitespace()
        .filter(|tok| tok.chars().any(|c| c.is_alphanumeric()))
        .count()
}

fn check_questions(
    config: &ChecksConfig,
    questions: &[QuestionInput],
    surface_cfg: Option<&SurfaceConfig>,
    is_deliverable: bool,
    compiled_bans: &[(&HardBan, Option<Regex>)],
    compiled_raw_ids: &[Regex],
    findings: &mut Vec<Finding>,
) {
    let max_q_chars = surface_cfg.and_then(|s| s.max_question_chars);
    let max_why_words = surface_cfg.and_then(|s| s.max_why_words);

    for (idx, q) in questions.iter().enumerate() {
        let num = idx + 1;
        let q_loc = format!("question {num}");
        let squashed_q = squash_ws(&q.question);

        if let Some(limit) = max_q_chars {
            let chars = squashed_q.chars().count();
            if chars > limit {
                push_finding(
                    findings,
                    &q.question,
                    0,
                    q.question.len(),
                    "question.too_long",
                    Severity::Review,
                    format!(
                        "Question {} is {} characters; keep it to {} or fewer and move the rest into the doc body.",
                        num, chars, limit
                    ),
                    None,
                    &q_loc,
                );
            }
        }

        let masked_q = mask_non_prose(&q.question);
        check_prose_chunk(
            config,
            &q.question,
            &masked_q,
            &q_loc,
            is_deliverable,
            compiled_bans,
            compiled_raw_ids,
            findings,
        );

        if let Some(why) = q.why.as_deref() {
            let why_loc = format!("question {num} why");
            let squashed_why = squash_ws(why);
            if let Some(limit) = max_why_words {
                let words = squashed_why.split_whitespace().count();
                if words > limit {
                    push_finding(
                        findings,
                        why,
                        0,
                        why.len(),
                        "question.why_too_long",
                        Severity::Review,
                        format!(
                            "Question {}'s why is {} words; keep it to {} words or fewer and move the rest into the doc body.",
                            num, words, limit
                        ),
                        None,
                        &why_loc,
                    );
                }
            }
            let masked_why = mask_non_prose(why);
            check_prose_chunk(
                config,
                why,
                &masked_why,
                &why_loc,
                is_deliverable,
                compiled_bans,
                compiled_raw_ids,
                findings,
            );
        }

        for (opt_idx, opt) in q.options.iter().enumerate() {
            let opt_loc = format!("question {} option {}", num, opt_idx + 1);
            let masked_opt = mask_non_prose(opt);
            check_prose_chunk(
                config,
                opt,
                &masked_opt,
                &opt_loc,
                is_deliverable,
                compiled_bans,
                compiled_raw_ids,
                findings,
            );
        }
    }
}

fn squash_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
