use rails_gate_writing::{
    default_spelling_forms, evaluate, handle_pre_tool_use, ChecksConfig, ColonLevel, EmojiPolicy,
    EvaluateRequest, HardBan, ParenthesesLevel, PreToolUseInput, PunctuationConfig,
    PunctuationLevel, QuestionInput, RetiredTerm, Severity, StructuralLevel, SurfaceConfig,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn spelling_forms_seeded_from_doc_spelling_py() {
    let forms = default_spelling_forms();
    // Spot-check every family from doc_spelling.py
    assert_eq!(forms.get("colour").map(String::as_str), Some("color"));
    assert_eq!(forms.get("favourites").map(String::as_str), Some("favorites"));
    assert_eq!(
        forms.get("neighbourhoods").map(String::as_str),
        Some("neighborhoods")
    );
    assert_eq!(
        forms.get("organisations").map(String::as_str),
        Some("organizations")
    );
    assert_eq!(forms.get("analysing").map(String::as_str), Some("analyzing"));
    assert_eq!(forms.get("centring").map(String::as_str), Some("centering"));
    assert_eq!(
        forms.get("travellers").map(String::as_str),
        Some("travelers")
    );
    assert_eq!(forms.get("cancelled").map(String::as_str), Some("canceled"));
    assert_eq!(forms.get("catalogues").map(String::as_str), Some("catalogs"));
    assert_eq!(forms.get("defence").map(String::as_str), Some("defense"));
    assert_eq!(forms.get("greyish").map(String::as_str), Some("grayish"));
    assert!(forms.len() >= 90, "expected full doc_spelling.py FORMS table");
}

#[test]
fn spelling_detects_british_and_skips_code_html_and_blockquotes() {
    let config = ChecksConfig::default();
    let text = r#"
We should organise the colour palette. FAVOURITE grey options work.

```rust
// colour and behaviour inside fenced code stay untouched
let licence = "grey";
```

~~~python
# tilde fence with summarise and theatre
~~~

Inline `colour` and ``organisation`` stay untouched.

> Quoted markdown with colour, favourite, and centre stays untouched.

<blockquote>Quoted HTML with behaviour and defence stays untouched.</blockquote>
<q>Inline quote with summarise stays untouched.</q>
<code>colour</code>
<pre>prioritise</pre>
<script>const colour = "grey";</script>
<style>.colour { color: grey; }</style>
<p>Visible HTML paragraph with <strong>analyse</strong> is checked.</p>
"#;

    let res = evaluate(
        &config,
        &EvaluateRequest {
            text: text.to_string(),
            surface: Some("messages".to_string()),
            ..EvaluateRequest::default()
        },
    );

    assert!(res.blocked);
    assert!(!res.ok);

    let spelling_hits: Vec<(&str, Option<&str>)> = res
        .findings
        .iter()
        .filter(|f| f.rule_id == "spelling.british")
        .map(|f| (&text[f.byte_start..f.byte_end], f.suggestion.as_deref()))
        .collect();

    assert_eq!(
        spelling_hits,
        vec![
            ("organise", Some("organize")),
            ("colour", Some("color")),
            ("FAVOURITE", Some("FAVORITE")),
            ("grey", Some("gray")),
            ("analyse", Some("analyze")),
        ]
    );
}

#[test]
fn punctuation_em_en_dash_emoji_exclamation_and_parens() {
    let config = ChecksConfig::default();
    let text = "Ship today \u{2014} fast \u{2013} with rocket \u{1F680} launch! See [docs](https://example.com/colour) (this parenthetical note) and table:\n| Metric (ms) | Value |\n| --- | --- |\n";

    // On deliverable surface (desk-docs), exclamation is blocked.
    let res_deliverable = evaluate(
        &config,
        &EvaluateRequest {
            text: text.to_string(),
            surface: Some("desk-docs".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_deliverable.blocked);
    let ids: Vec<&str> = res_deliverable
        .findings
        .iter()
        .map(|f| f.rule_id.as_str())
        .collect();
    assert!(ids.contains(&"punctuation.em_dash"));
    assert!(ids.contains(&"punctuation.en_dash"));
    assert!(ids.contains(&"emoji.forbid"));
    assert!(ids.contains(&"punctuation.exclamation"));
    assert!(ids.contains(&"punctuation.prose_parens"));
    // Link target `/colour` must NOT trigger British spelling; table `(ms)` must NOT trigger prose parens.
    assert!(!ids.contains(&"spelling.british"));
    assert_eq!(
        res_deliverable
            .findings
            .iter()
            .filter(|f| f.rule_id == "punctuation.prose_parens")
            .count(),
        1
    );

    // Verify UTF-16 offset accuracy after surrogate-pair emoji.
    let excl = res_deliverable
        .findings
        .iter()
        .find(|f| f.rule_id == "punctuation.exclamation")
        .expect("exclamation finding");
    assert_eq!(
        excl.utf16_start,
        text[..excl.byte_start].encode_utf16().count()
    );
    assert_eq!(excl.utf16_end, text[..excl.byte_end].encode_utf16().count());

    // On non-deliverable surface (messages), exclamation is allowed.
    let res_msg = evaluate(
        &config,
        &EvaluateRequest {
            text: "Great work!".to_string(),
            surface: Some("messages".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_msg.ok);
    assert!(res_msg.findings.is_empty());

    // Emoji allowed when policy is Allow.
    let allow_emoji_cfg = ChecksConfig {
        emoji_policy: EmojiPolicy::Allow,
        ..ChecksConfig::default()
    };
    let res_emoji = evaluate(
        &allow_emoji_cfg,
        &EvaluateRequest {
            text: "Ship it \u{1F680}".to_string(),
            surface: Some("messages".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_emoji.ok);
    assert!(res_emoji.findings.is_empty());
}

#[test]
fn hard_bans_literal_regex_and_surface_filtering() {
    let config = ChecksConfig {
        hard_bans: vec![
            HardBan {
                id: "three-parts".to_string(),
                pattern: "three parts, built in order".to_string(),
                regex: false,
                flags: None,
                replacement: Some("Name the steps directly.".to_string()),
                severity: Severity::Review,
                origin: None,
                surfaces: None,
            },
            HardBan {
                id: "ai-vocab".to_string(),
                pattern: r"\b(delve|tapestry|pivotal)\b".to_string(),
                regex: true,
                flags: Some("i".to_string()),
                replacement: Some("Use a plain verb.".to_string()),
                severity: Severity::Block,
                origin: None,
                surfaces: None,
            },
            HardBan {
                id: "landing-only".to_string(),
                pattern: "fastest".to_string(),
                regex: false,
                flags: None,
                replacement: Some("Describe behavior directly.".to_string()),
                severity: Severity::Block,
                origin: None,
                surfaces: Some(vec!["landing".to_string()]),
            },
        ],
        ..ChecksConfig::default()
    };

    let text = "We ship in Three Parts, built in order. Let us DELVE into the fastest path.";

    let res_messages = evaluate(
        &config,
        &EvaluateRequest {
            text: text.to_string(),
            surface: Some("messages".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_messages.blocked);
    let msg_ids: Vec<&str> = res_messages
        .findings
        .iter()
        .map(|f| f.rule_id.as_str())
        .collect();
    assert!(msg_ids.contains(&"hard_ban.three-parts"));
    assert!(msg_ids.contains(&"hard_ban.ai-vocab"));
    assert!(!msg_ids.contains(&"hard_ban.landing-only"));

    let res_landing = evaluate(
        &config,
        &EvaluateRequest {
            text: text.to_string(),
            surface: Some("landing".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_landing
        .findings
        .iter()
        .any(|f| f.rule_id == "hard_ban.landing-only"));
}

#[test]
fn retired_terms_and_raw_ids() {
    let config = ChecksConfig {
        retired_terms: vec![RetiredTerm {
            term: "primitive".to_string(),
            replacement: "Writing style".to_string(),
            severity: None,
        }],
        ..ChecksConfig::default()
    };

    let text = "The new primitive runs for user_abc12345 in session 550e8400-e29b-41d4-a716-446655440000.";
    let res = evaluate(
        &config,
        &EvaluateRequest {
            text: text.to_string(),
            surface: Some("desk-docs".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res.blocked);
    assert!(res.findings.iter().any(|f| f.rule_id == "retired_term"
        && f.suggestion.as_deref() == Some("Writing style")));
    assert_eq!(
        res.findings.iter().filter(|f| f.rule_id == "raw_id").count(),
        2
    );

    // On agent-docs, raw IDs are allowed.
    let res_agent = evaluate(
        &config,
        &EvaluateRequest {
            text: "Inspect user_abc12345 and 550e8400-e29b-41d4-a716-446655440000.".to_string(),
            surface: Some("agent-docs".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_agent.ok);
    assert!(res_agent.findings.is_empty());
}

#[test]
fn surface_word_caps_warn_and_block() {
    let mut config = ChecksConfig::default();
    let mut surfaces = BTreeMap::new();
    surfaces.insert(
        "brief".to_string(),
        SurfaceConfig {
            max_section_words_warn: Some(10),
            max_section_words_block: Some(25),
            max_doc_words_warn: Some(30),
            max_doc_words_block: Some(50),
            max_question_chars: None,
            max_why_words: None,
            deliverable: Some(false),
        },
    );
    config.surfaces = surfaces;

    // Warn-only: section has 15 words (>10 warn, <=25 block), doc has 15 words (<=30).
    let warn_text = "# Intro\n".to_string() + &"word ".repeat(14);
    let res_warn = evaluate(
        &config,
        &EvaluateRequest {
            text: warn_text,
            surface: Some("brief".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_warn.ok);
    assert!(!res_warn.blocked);
    assert!(res_warn
        .findings
        .iter()
        .any(|f| f.rule_id == "surface.section_words" && f.severity == Severity::Review));

    // Block: section has 30 words (>25) and total doc has 60 words (>50).
    let block_text = format!(
        "# First\n{}\n# Second\n{}\n",
        "alpha ".repeat(30),
        "beta ".repeat(30)
    );
    let res_block = evaluate(
        &config,
        &EvaluateRequest {
            text: block_text,
            surface: Some("brief".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res_block.blocked);
    assert!(res_block
        .findings
        .iter()
        .any(|f| f.rule_id == "surface.section_words" && f.severity == Severity::Block));
    assert!(res_block
        .findings
        .iter()
        .any(|f| f.rule_id == "surface.doc_words" && f.severity == Severity::Block));
}

#[test]
fn question_length_and_why_caps() {
    let config = ChecksConfig::default();
    let long_q = "Should we migrate every single legacy writing linter into the compiled checks file before the next release cutover window closes tonight?";
    assert!(long_q.chars().count() > 120);
    let long_why = "This matters because ".to_string() + &"extra ".repeat(26) + "context.";

    let res = evaluate(
        &config,
        &EvaluateRequest {
            text: "Short clean body.".to_string(),
            surface: Some("desk-docs".to_string()),
            questions: vec![QuestionInput {
                question: long_q.to_string(),
                why: Some(long_why),
                options: vec!["Keep colour".to_string()],
            }],
            ..EvaluateRequest::default()
        },
    );

    assert!(res
        .findings
        .iter()
        .any(|f| f.rule_id == "question.too_long" && f.severity == Severity::Review));
    assert!(res
        .findings
        .iter()
        .any(|f| f.rule_id == "question.why_too_long" && f.severity == Severity::Review));
    // British spelling in option still blocks.
    assert!(res.blocked);
    assert!(res
        .findings
        .iter()
        .any(|f| f.rule_id == "spelling.british" && f.location.as_deref() == Some("question 1 option 1")));
}

#[test]
fn writing_checks_json_roundtrip() {
    let raw = json!({
        "version": 1,
        "compile_hash": "sha256:deadbeef",
        "locale": "en-US",
        "spelling": { "colour": "color" },
        "punctuation": {
            "no_em_dash": true,
            "no_en_dash": true,
            "no_exclamation_in_deliverables": true,
            "no_prose_parens": false
        },
        "emoji_policy": "forbid_in_agent_prose",
        "hard_bans": [
            {
                "id": "no-synergy",
                "pattern": "synergy",
                "regex": false,
                "replacement": "teamwork",
                "severity": "block",
                "surfaces": ["investor"]
            }
        ],
        "retired_terms": [
            { "word": "synergy", "use": "coordination" }
        ],
        "surfaces": {
            "investor": { "deliverable": true, "max_doc_words_warn": 500 }
        },
        "raw_id_patterns": ["\\buser_[0-9]+\\b"]
    });

    let cfg: ChecksConfig = serde_json::from_value(raw).expect("valid writing-checks.json");
    assert_eq!(cfg.checks_format, 1);
    assert_eq!(cfg.compile_hash.as_deref(), Some("sha256:deadbeef"));
    assert_eq!(
        cfg.punctuation,
        PunctuationConfig {
            em_dash: PunctuationLevel::Forbid,
            en_dash: PunctuationLevel::Forbid,
            parentheses: ParenthesesLevel::Allow,
            colons: ColonLevel::MaxOnePerParagraph,
            spaced_hyphen_dash: PunctuationLevel::Forbid,
            exclamation_in_deliverables: PunctuationLevel::Forbid,
        }
    );
    let res = evaluate(
        &cfg,
        &EvaluateRequest {
            text: "Our colour synergy works for user_42!".to_string(),
            surface: Some("investor".to_string()),
            ..EvaluateRequest::default()
        },
    );
    assert!(res.blocked);
    assert!(res.findings.iter().any(|f| f.rule_id == "spelling.british"));
    assert!(res.findings.iter().any(|f| f.rule_id == "hard_ban.no-synergy"));
    assert!(res.findings.iter().any(|f| f.rule_id == "retired_term"));
    assert!(res.findings.iter().any(|f| f.rule_id == "raw_id"));
    assert!(res
        .findings
        .iter()
        .any(|f| f.rule_id == "punctuation.exclamation"));
}

#[test]
fn pre_tool_use_hook_parsing_and_decisions() {
    let config = ChecksConfig::default();

    // 1. hold_raise with British spelling -> deny
    let hold_input = PreToolUseInput {
        tool_name: "mcp__rails__hold_raise".to_string(),
        tool_input: json!({
            "title": "Status update",
            "body": "We should organise the colour scheme."
        }),
    };
    let out = handle_pre_tool_use(&config, &hold_input);
    assert_eq!(out.hook_specific_output.permission_decision, "deny");
    assert!(out
        .hook_specific_output
        .permission_decision_reason
        .as_deref()
        .unwrap_or("")
        .contains("spelling.british"));

    // 2. doc_patch clean -> allow
    let patch_input = PreToolUseInput {
        tool_name: "doc_patch".to_string(),
        tool_input: json!({
            "markdown": "We organized the color palette cleanly."
        }),
    };
    let out_clean = handle_pre_tool_use(&config, &patch_input);
    assert_eq!(out_clean.hook_specific_output.permission_decision, "allow");
    assert!(out_clean.evaluation.as_ref().is_some_and(|e| e.ok));

    // 3. Bash invoking rails-one-doc with bad title -> deny
    let bash_doc = PreToolUseInput {
        tool_name: "Bash".to_string(),
        tool_input: json!({
            "command": "rails-one-doc publish --title \"Organise colour\" --summary \"All good.\""
        }),
    };
    let out_bash = handle_pre_tool_use(&config, &bash_doc);
    assert_eq!(out_bash.hook_specific_output.permission_decision, "deny");

    // 4. Unrelated tool -> allow without evaluation (isolated from Security Floors 1-6)
    let other = PreToolUseInput {
        tool_name: "Bash".to_string(),
        tool_input: json!({ "command": "git status" }),
    };
    let out_other = handle_pre_tool_use(&config, &other);
    assert_eq!(out_other.hook_specific_output.permission_decision, "allow");
    assert!(out_other.evaluation.is_none());
}

#[test]
fn cli_check_and_hook_exit_codes() {
    let bin = env!("CARGO_BIN_EXE_rails-gate-writing");

    // Clean prose -> exit 0
    let mut clean = Command::new(bin)
        .args(["check", "--surface", "messages", "--input", "-", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn rails-gate-writing");
    clean
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"We organized the color palette.")
        .unwrap();
    let out = clean.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["blocked"], false);

    // Blocked prose -> exit 2
    let mut blocked = Command::new(bin)
        .args(["check", "--surface", "desk-docs", "--input", "-", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn rails-gate-writing");
    blocked
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"We should organise this colour!")
        .unwrap();
    let out_b = blocked.wait_with_output().unwrap();
    assert_eq!(out_b.status.code(), Some(2));
    let parsed_b: serde_json::Value = serde_json::from_slice(&out_b.stdout).unwrap();
    assert_eq!(parsed_b["blocked"], true);

    // Hook subcommand via stdin -> exit 0 with structured JSON
    let mut hook_cmd = Command::new(bin)
        .args(["hook"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    hook_cmd
        .stdin
        .as_mut()
        .unwrap()
        .write_all(br#"{"tool_name":"hold_raise","tool_input":{"body":"Check colour now"}}"#)
        .unwrap();
    let out_h = hook_cmd.wait_with_output().unwrap();
    assert_eq!(out_h.status.code(), Some(0));
    let parsed_h: serde_json::Value = serde_json::from_slice(&out_h.stdout).unwrap();
    assert_eq!(parsed_h["hookSpecificOutput"]["permissionDecision"], "deny");
}

#[test]
fn benchmark_1000_word_document_under_5ms() {
    let config = ChecksConfig {
        hard_bans: vec![
            HardBan {
                id: "ai-vocab".to_string(),
                pattern: r"\b(delve|tapestry|testament|underscores?|pivotal|vibrant|fostering|garner|interplay|intricate|showcasing)\b".to_string(),
                regex: true,
                flags: Some("i".to_string()),
                replacement: Some("Use a plain verb.".to_string()),
                severity: Severity::Block,
                origin: None,
                surfaces: None,
            },
            HardBan {
                id: "three-parts".to_string(),
                pattern: "three parts, built in order".to_string(),
                regex: false,
                flags: None,
                replacement: Some("List the steps directly.".to_string()),
                severity: Severity::Review,
                origin: None,
                surfaces: None,
            },
        ],
        retired_terms: vec![RetiredTerm {
            term: "primitive".to_string(),
            replacement: "Writing style".to_string(),
            severity: None,
        }],
        ..ChecksConfig::default()
    };

    // Build a realistic 1,000-word markdown document with headings, code block, and blockquote.
    let paragraph = "The compiler reads the writing manifest and resolves rules across owner voice, surface mode, and active model quirks. Every check runs locally without network calls or model inference so local hooks stay fast and predictable for daily engineering work across teams. ";
    let mut doc = String::from("# Architecture Overview\n\n");
    for s in 0..5 {
        doc.push_str(&format!("## Section {}\n\n", s + 1));
        for _ in 0..5 {
            doc.push_str(paragraph);
        }
        doc.push_str("\n\n```rust\nlet colour = \"grey\";\n```\n\n> Quoted text with favour.\n\n");
    }
    let word_count = doc.split_whitespace().count();
    assert!(
        word_count >= 1000,
        "expected >= 1000 words, got {word_count}"
    );

    let req = EvaluateRequest {
        text: doc,
        surface: Some("desk-docs".to_string()),
        ..EvaluateRequest::default()
    };

    // Warmup once, then measure median of 5 runs.
    let _ = evaluate(&config, &req);
    let mut samples = Vec::new();
    for _ in 0..5 {
        let r = evaluate(&config, &req);
        samples.push(r.elapsed_us);
    }
    samples.sort_unstable();
    let median_us = samples[samples.len() / 2];
    eprintln!(
        "benchmark_1000_word_document: words={word_count}, samples_us={samples:?}, median_us={median_us}"
    );
    assert!(
        median_us < 5_000,
        "1,000-word evaluation took {median_us} us, exceeding 5,000 us (5 ms) budget"
    );
}

#[test]
fn canonical_compiled_desk_docs_conformance_and_latency() {
    let fixture = include_str!("fixtures/compiled-desk-docs.json");
    let config = ChecksConfig::from_json(fixture)
        .expect("ChecksConfig::from_json must parse canonical WritingChecksJson with zero errors");

    // 1. Verify canonical schema fields deserialized accurately.
    assert_eq!(config.checks_format, 1);
    let hash = config.compile_hash.as_deref().expect("compile_hash");
    assert_eq!(hash.len(), 64);
    assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(config.surface.as_deref(), Some("desk-docs"));
    assert_eq!(config.writing_as.as_deref(), Some("agent"));
    assert_eq!(config.locale, "en-US");
    assert_eq!(config.emoji_policy, EmojiPolicy::PreserveUserOnly);
    assert_eq!(config.punctuation.em_dash, PunctuationLevel::Forbid);
    assert_eq!(config.punctuation.en_dash, PunctuationLevel::Forbid);
    assert_eq!(
        config.punctuation.spaced_hyphen_dash,
        PunctuationLevel::Forbid
    );
    assert_eq!(
        config.punctuation.parentheses,
        ParenthesesLevel::ForbidProse
    );
    assert_eq!(config.punctuation.colons, ColonLevel::MaxOnePerParagraph);
    assert_eq!(
        config.punctuation.exclamation_in_deliverables,
        PunctuationLevel::Warn
    );
    assert!(config.spelling_forms.len() >= 90);
    assert!(config.hard_bans.len() >= 5);
    assert!(config
        .hard_bans
        .iter()
        .any(|b| b.id == "neon-heres-a" && b.origin.as_deref() == Some("model:gemini-4-neon")));
    assert_eq!(
        config.forbid_jargon,
        vec!["subagent".to_string(), "executor".to_string()]
    );
    assert_eq!(config.retired_terms.len(), 1);
    assert_eq!(config.retired_terms[0].term, "primitive");
    assert_eq!(config.retired_terms[0].replacement, "Writing style");
    assert_eq!(
        config.structural_checks.raw_ids_in_prose,
        StructuralLevel::Error
    );
    assert_eq!(
        config.structural_checks.retired_glossary_terms,
        StructuralLevel::Warn
    );
    assert_eq!(
        config.structural_checks.claims_done_on_hold,
        StructuralLevel::Error
    );
    assert_eq!(config.structural_checks.rhythm_min_sentences, 6);
    assert_eq!(config.limits.section_words_warn, Some(120));
    assert_eq!(config.limits.doc_words_warn, Some(600));
    assert_eq!(config.limits.section_words_block, Some(400));
    assert_eq!(config.limits.doc_words_block, Some(2000));
    assert_eq!(config.limits.question_chars_warn, Some(120));
    assert_eq!(config.limits.question_why_words_warn, Some(25));
    assert_eq!(config.limits.forbid_inbox_cta, Some(true));
    assert_eq!(
        config.keep_list,
        vec![
            "game-changer".to_string(),
            "three parts, built in order".to_string()
        ]
    );
    assert_eq!(config.active_model.as_deref(), Some("gemini-4-neon"));

    // 2. Clean sample doc evaluates cleanly with zero findings.
    let clean_doc = "# Release Plan\n\nWe ship the compiled writing checks on Tuesday. Each hook reads the JSON file and validates prose locally.\n";
    let clean_res = evaluate(
        &config,
        &EvaluateRequest {
            text: clean_doc.to_string(),
            ..EvaluateRequest::default()
        },
    );
    assert!(
        clean_res.ok && !clean_res.blocked && clean_res.findings.is_empty(),
        "expected clean doc to have zero findings, got: {:?}",
        clean_res.findings
    );

    // 3. Catch spelling, em-dash, spaced-hyphen, colons, hard-ban, jargon, retired-term,
    //    word-cap, and question-cap violations.
    let over_section = "word ".repeat(125);
    let dirty_doc = format!(
        "Here's a breakdown of the colour palette \u{2014} fast - clean.\n\n\
         First: note one: note two.\n\n\
         Let us delve into the primitive subagent workflow. It is worth noting that the executor runs locally.\n\n\
         ## Oversized Section\n\n{over_section}\n"
    );
    let long_q = "Should we migrate every single legacy writing linter into the compiled checks file before the next release cutover window closes tonight?";
    let long_why = "This matters because ".to_string() + &"extra ".repeat(26) + "context.";

    let dirty_res = evaluate(
        &config,
        &EvaluateRequest {
            text: dirty_doc,
            questions: vec![QuestionInput {
                question: long_q.to_string(),
                why: Some(long_why),
                options: vec!["Ship now".to_string()],
            }],
            ..EvaluateRequest::default()
        },
    );
    assert!(dirty_res.blocked);
    let rule_ids: Vec<&str> = dirty_res
        .findings
        .iter()
        .map(|f| f.rule_id.as_str())
        .collect();
    assert!(rule_ids.contains(&"spelling.british"), "missing spelling: {rule_ids:?}");
    assert!(rule_ids.contains(&"punctuation.em_dash"), "missing em_dash: {rule_ids:?}");
    assert!(
        rule_ids.contains(&"punctuation.spaced_hyphen_dash"),
        "missing spaced_hyphen_dash: {rule_ids:?}"
    );
    assert!(rule_ids.contains(&"punctuation.colons"), "missing colons: {rule_ids:?}");
    assert!(
        rule_ids.contains(&"hard_ban.ai-vocab-delve"),
        "missing hard_ban.ai-vocab-delve: {rule_ids:?}"
    );
    assert!(
        rule_ids.contains(&"hard_ban.ai-phrase-worth-noting"),
        "missing hard_ban.ai-phrase-worth-noting: {rule_ids:?}"
    );
    assert!(
        rule_ids.contains(&"hard_ban.neon-heres-a"),
        "missing hard_ban.neon-heres-a: {rule_ids:?}"
    );
    assert!(rule_ids.contains(&"jargon.forbid"), "missing jargon.forbid: {rule_ids:?}");
    assert!(rule_ids.contains(&"retired_term"), "missing retired_term: {rule_ids:?}");
    assert!(
        rule_ids.contains(&"surface.section_words"),
        "missing surface.section_words: {rule_ids:?}"
    );
    assert!(
        rule_ids.contains(&"question.too_long"),
        "missing question.too_long: {rule_ids:?}"
    );
    assert!(
        rule_ids.contains(&"question.why_too_long"),
        "missing question.why_too_long: {rule_ids:?}"
    );

    // 4. Respect keep_list: soft warnings matching keep_list entries are suppressed.
    let kept_doc = "This release is a game-changer with three parts, built in order.";
    let kept_res = evaluate(
        &config,
        &EvaluateRequest {
            text: kept_doc.to_string(),
            ..EvaluateRequest::default()
        },
    );
    assert!(
        kept_res.ok && kept_res.findings.is_empty(),
        "expected keep_list to suppress soft warnings, got: {:?}",
        kept_res.findings
    );

    // 5. 1,000-word benchmark against canonical compiled fixture stays under 5 ms.
    let paragraph = "The compiler reads the writing manifest and resolves rules across owner voice, surface mode, and active model quirks. Every check runs locally without network calls or model inference so local hooks stay fast and predictable for daily engineering work across teams. ";
    let mut doc = String::from("# Architecture Overview\n\n");
    for s in 0..5 {
        doc.push_str(&format!("## Section {}\n\n", s + 1));
        for _ in 0..5 {
            doc.push_str(paragraph);
        }
        doc.push_str("\n\n```rust\nlet colour = \"grey\";\n```\n\n> Quoted text with favour.\n\n");
    }
    let word_count = doc.split_whitespace().count();
    assert!(word_count >= 1000, "expected >= 1000 words, got {word_count}");

    let req = EvaluateRequest {
        text: doc,
        ..EvaluateRequest::default()
    };
    let _ = evaluate(&config, &req);
    let mut samples = Vec::new();
    for _ in 0..5 {
        samples.push(evaluate(&config, &req).elapsed_us);
    }
    samples.sort_unstable();
    let median_us = samples[samples.len() / 2];
    eprintln!(
        "canonical_compiled_desk_docs_1000w: words={word_count}, samples_us={samples:?}, median_us={median_us}"
    );
    assert!(
        median_us < 5_000,
        "1,000-word canonical evaluation took {median_us} us, exceeding 5,000 us (5 ms) budget"
    );
}
