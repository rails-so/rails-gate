use rails_gate_writing::{
    evaluate, handle_pre_tool_use, ChecksConfig, EvaluateRequest, PreToolUseInput, Severity,
};
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return ExitCode::from(1);
    }

    match args[0].as_str() {
        "check" => run_check(&args[1..]),
        "hook" => run_hook(&args[1..]),
        "-h" | "--help" | "help" => {
            print_usage();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("rails-gate-writing: unknown subcommand '{other}'");
            print_usage();
            ExitCode::from(1)
        }
    }
}

fn print_usage() {
    eprintln!(
        "usage:\n  rails-gate-writing check [--checks <file>] [--surface <surface>] [--input <file>|-] [--json]\n  rails-gate-writing hook [--checks <file>]"
    );
}

fn load_config(checks_path: Option<PathBuf>) -> Result<ChecksConfig, String> {
    match checks_path {
        Some(path) => ChecksConfig::from_file(&path),
        None => Ok(ChecksConfig::default()),
    }
}

fn run_check(args: &[String]) -> ExitCode {
    let mut checks_path: Option<PathBuf> = None;
    let mut surface: Option<String> = None;
    let mut input_path: Option<String> = None;
    let mut json_output = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--checks" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("rails-gate-writing: --checks requires a file path");
                    return ExitCode::from(1);
                }
                checks_path = Some(PathBuf::from(&args[i]));
            }
            "--surface" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("rails-gate-writing: --surface requires a surface name");
                    return ExitCode::from(1);
                }
                surface = Some(args[i].clone());
            }
            "--input" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("rails-gate-writing: --input requires a file path or '-'");
                    return ExitCode::from(1);
                }
                input_path = Some(args[i].clone());
            }
            "--json" => {
                json_output = true;
            }
            "-h" | "--help" => {
                print_usage();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("rails-gate-writing: unknown option '{other}'");
                return ExitCode::from(1);
            }
        }
        i += 1;
    }

    let config = match load_config(checks_path) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("rails-gate-writing: {err}");
            return ExitCode::from(1);
        }
    };

    let text = match input_path.as_deref() {
        None | Some("-") => {
            let mut buf = String::new();
            if let Err(err) = io::stdin().read_to_string(&mut buf) {
                eprintln!("rails-gate-writing: failed to read stdin: {err}");
                return ExitCode::from(1);
            }
            buf
        }
        Some(path) => match fs::read_to_string(path) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("rails-gate-writing: failed to read {path}: {err}");
                return ExitCode::from(1);
            }
        },
    };

    let req = EvaluateRequest {
        text,
        surface,
        ..EvaluateRequest::default()
    };
    let result = evaluate(&config, &req);

    if json_output {
        match serde_json::to_string_pretty(&result) {
            Ok(out) => println!("{out}"),
            Err(err) => {
                eprintln!("rails-gate-writing: failed to serialize output: {err}");
                return ExitCode::from(1);
            }
        }
    } else if result.findings.is_empty() {
        println!("ok ({} us)", result.elapsed_us);
    } else {
        for f in &result.findings {
            let sev = match f.severity {
                Severity::Block => "block",
                Severity::Review => "review",
                Severity::Note => "note",
            };
            let loc = f.location.as_deref().unwrap_or("body");
            if let Some(sug) = &f.suggestion {
                eprintln!(
                    "{sev} [{rule}] ({loc} {start}..{end}): {msg} (suggestion: {sug})",
                    rule = f.rule_id,
                    start = f.byte_start,
                    end = f.byte_end,
                    msg = f.message,
                );
            } else {
                eprintln!(
                    "{sev} [{rule}] ({loc} {start}..{end}): {msg}",
                    rule = f.rule_id,
                    start = f.byte_start,
                    end = f.byte_end,
                    msg = f.message,
                );
            }
        }
    }

    if result.blocked {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

fn run_hook(args: &[String]) -> ExitCode {
    let mut checks_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--checks" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("rails-gate-writing: --checks requires a file path");
                    return ExitCode::from(1);
                }
                checks_path = Some(PathBuf::from(&args[i]));
            }
            "-h" | "--help" => {
                print_usage();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("rails-gate-writing: unknown option '{other}'");
                return ExitCode::from(1);
            }
        }
        i += 1;
    }

    let config = match load_config(checks_path) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("rails-gate-writing: {err}");
            return ExitCode::from(1);
        }
    };

    let mut buf = String::new();
    if let Err(err) = io::stdin().read_to_string(&mut buf) {
        eprintln!("rails-gate-writing: failed to read stdin: {err}");
        return ExitCode::from(1);
    }

    let payload: PreToolUseInput = match serde_json::from_str(&buf) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("rails-gate-writing: invalid PreToolUse JSON: {err}");
            return ExitCode::from(1);
        }
    };

    let output = handle_pre_tool_use(&config, &payload);
    match serde_json::to_string(&output) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("rails-gate-writing: failed to serialize hook output: {err}");
            return ExitCode::from(1);
        }
    }

    ExitCode::SUCCESS
}
