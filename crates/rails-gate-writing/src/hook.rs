use crate::check::{evaluate, EvaluateRequest, EvaluateResult, QuestionInput};
use crate::config::{ChecksConfig, Severity};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
pub struct PreToolUseInput {
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub tool_input: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSpecificOutput {
    pub hook_event_name: &'static str,
    pub permission_decision: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_decision_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_context: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HookOutput {
    pub hook_specific_output: HookSpecificOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluation: Option<EvaluateResult>,
}

/// Evaluate a Claude/Codex `PreToolUse` payload for `hold_raise`, `doc_patch`,
/// and `rails-one-doc`. Any other tool passes through untouched without touching
/// Security Floors 1-6.
pub fn handle_pre_tool_use(config: &ChecksConfig, input: &PreToolUseInput) -> HookOutput {
    let Some(req) = extract_request(input) else {
        return HookOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PreToolUse",
                permission_decision: "allow",
                permission_decision_reason: None,
                additional_context: None,
            },
            evaluation: None,
        };
    };

    let result = evaluate(config, &req);
    if result.blocked {
        let reasons: Vec<String> = result
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Block)
            .take(5)
            .map(|f| format!("[{}] {}", f.rule_id, f.message))
            .collect();
        let reason = format!(
            "rails-gate-writing blocked {} prose violation(s): {}",
            result
                .findings
                .iter()
                .filter(|f| f.severity == Severity::Block)
                .count(),
            reasons.join(" | ")
        );
        HookOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PreToolUse",
                permission_decision: "deny",
                permission_decision_reason: Some(reason),
                additional_context: None,
            },
            evaluation: Some(result),
        }
    } else {
        let additional_context = if !result.findings.is_empty() {
            let notes: Vec<String> = result
                .findings
                .iter()
                .take(5)
                .map(|f| format!("[{}] {}", f.rule_id, f.message))
                .collect();
            Some(format!(
                "rails-gate-writing advisory ({} finding(s)): {}",
                result.findings.len(),
                notes.join(" | ")
            ))
        } else {
            None
        };
        HookOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PreToolUse",
                permission_decision: "allow",
                permission_decision_reason: None,
                additional_context,
            },
            evaluation: Some(result),
        }
    }
}

pub fn extract_request(input: &PreToolUseInput) -> Option<EvaluateRequest> {
    let name = input.tool_name.as_str();
    let lower = name.to_ascii_lowercase();

    if is_tool_match(&lower, "hold_raise") {
        return Some(extract_from_object(&input.tool_input, "messages"));
    }

    if is_tool_match(&lower, "doc_patch") {
        return Some(extract_from_object(&input.tool_input, "desk-docs"));
    }

    if lower.contains("rails-one-doc") || lower.contains("rails_one_doc") {
        return Some(extract_from_object(&input.tool_input, "desk-docs"));
    }

    // Shell / Bash tool invoking `rails-one-doc`
    if matches!(lower.as_str(), "bash" | "shell" | "run_command" | "exec") {
        if let Some(cmd) = input
            .tool_input
            .get("command")
            .or_else(|| input.tool_input.get("cmd"))
            .and_then(Value::as_str)
        {
            if cmd.contains("rails-one-doc") {
                return Some(extract_from_rails_one_doc_command(cmd));
            }
        }
    }

    None
}

fn is_tool_match(lower_name: &str, target: &str) -> bool {
    lower_name == target
        || lower_name.ends_with(&format!("__{target}"))
        || lower_name.ends_with(&format!("_{target}"))
        || lower_name.ends_with(&format!(".{target}"))
}

fn extract_from_object(val: &Value, default_surface: &str) -> EvaluateRequest {
    let mut parts = Vec::new();
    let mut title = None;
    let mut surface = Some(default_surface.to_string());
    let mut questions = Vec::new();

    if let Some(obj) = val.as_object() {
        if let Some(s) = obj.get("surface").and_then(Value::as_str) {
            surface = Some(s.to_string());
        }
        if let Some(t) = obj.get("title").and_then(Value::as_str) {
            title = Some(t.to_string());
        }
        for key in [
            "text",
            "body",
            "markdown",
            "html",
            "content",
            "message",
            "draft",
            "summary",
            "description",
            "reason",
            "patch",
        ] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                if !s.is_empty() {
                    parts.push(s.to_string());
                }
            }
        }
        if let Some(ops) = obj.get("ops").and_then(Value::as_array) {
            for op in ops {
                for key in ["text", "content", "markdown", "html", "body"] {
                    if let Some(s) = op.get(key).and_then(Value::as_str) {
                        if !s.is_empty() {
                            parts.push(s.to_string());
                        }
                    }
                }
            }
        }
        if let Some(qs) = obj.get("questions").and_then(Value::as_array) {
            for q in qs {
                if let Some(qobj) = q.as_object() {
                    let question = qobj
                        .get("question")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let why = qobj
                        .get("why")
                        .and_then(Value::as_str)
                        .map(|s| s.to_string());
                    let options: Vec<String> = qobj
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| {
                                    item.as_str()
                                        .or_else(|| item.get("label").and_then(Value::as_str))
                                        .map(|s| s.to_string())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if !question.is_empty() || why.is_some() || !options.is_empty() {
                        questions.push(QuestionInput {
                            question,
                            why,
                            options,
                        });
                    }
                }
            }
        }
    }

    EvaluateRequest {
        text: parts.join("\n\n"),
        surface,
        title,
        questions,
        deliverable: None,
    }
}

fn extract_from_rails_one_doc_command(cmd: &str) -> EvaluateRequest {
    let mut title = None;
    let mut text = String::new();

    if let Some(t) = extract_flag_value(cmd, "--title") {
        title = Some(t);
    }
    if let Some(summary) = extract_flag_value(cmd, "--summary") {
        text = summary;
    }

    EvaluateRequest {
        text,
        surface: Some("desk-docs".to_string()),
        title,
        questions: Vec::new(),
        deliverable: None,
    }
}

fn extract_flag_value(cmd: &str, flag: &str) -> Option<String> {
    let idx = cmd.find(flag)?;
    let rest = cmd[idx + flag.len()..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(stripped[..end].to_string())
    } else if let Some(stripped) = rest.strip_prefix('\'') {
        let end = stripped.find('\'')?;
        Some(stripped[..end].to_string())
    } else {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        if end == 0 {
            None
        } else {
            Some(rest[..end].to_string())
        }
    }
}
