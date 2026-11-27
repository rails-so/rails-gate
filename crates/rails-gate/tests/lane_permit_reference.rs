use rails_gate::lane_permits::*;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = env::temp_dir().join(format!("rails-gate-{nonce}-{}", std::process::id()));
        fs::create_dir(&path).expect("create fixture");
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(path: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(path)
        .args(args)
        .output()
        .expect("git fixture command");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

struct RunnerPolicy(PathBuf);

impl CommandPolicy for RunnerPolicy {
    fn evaluate(&self, input: LaneCommand<'_>) -> CommandVerdict {
        let mode = match input.mode {
            RuntimeMode::ApprovalRequired => "approval-required",
            RuntimeMode::AutoAcceptEdits => "auto-accept-edits",
            RuntimeMode::Auto => "auto",
            RuntimeMode::FullAccess => "full-access",
        };
        let output = Command::new("node")
            .args([
                "--input-type=module",
                "--eval",
                r#"import { pathToFileURL } from 'node:url';
const [source, prompt, worktree, root, mode] = process.argv.slice(1);
const { permitOf } = await import(pathToFileURL(source));
const { allow } = permitOf(prompt, { worktree, root, mode });
if (typeof allow !== 'boolean') process.exit(2);
process.stdout.write(allow ? 'allow' : 'deny');"#,
                "--",
            ])
            .arg(&self.0)
            .arg(input.prompt)
            .arg(input.worktree)
            .arg(input.project_root)
            .arg(mode)
            .output();
        match output {
            Ok(output) if output.status.success() => match output.stdout.as_slice() {
                b"allow" => CommandVerdict::Allow,
                b"deny" => CommandVerdict::Deny,
                _ => CommandVerdict::Unavailable,
            },
            _ => CommandVerdict::Unavailable,
        }
    }
}

#[test]
#[ignore = "requires the private Rails One command classifier; see README"]
fn bridge_decisions_use_the_actual_runner_classifier() {
    let source = fs::canonicalize(
        env::var_os("RAILS_LANE_PERMIT_RULE").expect("set RAILS_LANE_PERMIT_RULE"),
    )
    .expect("canonical policy source");
    let policy = RunnerPolicy(source);
    let fixture = Fixture::new();
    let root = fixture.0.join("project");
    let worktree = fixture.0.join("lane");
    fs::create_dir(&root).expect("project fixture");
    git(&root, &["init", "--quiet", "--template="]);
    fs::write(root.join("notes"), "fixture").expect("fixture notes");
    git(&root, &["add", "notes"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Rails Gate Test",
            "-c",
            "user.email=rails-gate@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            "fixture",
        ],
    );
    git(
        &root,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            worktree.to_str().expect("UTF-8 fixture worktree"),
        ],
    );
    std::os::unix::fs::symlink(root.join("notes"), worktree.join("outside")).expect("symlink");

    let scope = Scope {
        tenant: "tenant".into(),
        person: "person".into(),
        lane: "lane".into(),
        agent: "agent".into(),
        environment: "environment".into(),
        project: "project".into(),
        thread: "thread".into(),
        run: "run".into(),
    };
    let lane = LiveLane {
        scope: &scope,
        role: ThreadRole::Lane,
        mode: RuntimeMode::AutoAcceptEdits,
        interaction: InteractionMode::Default,
        worktree: &worktree,
        project_root: &root,
        active: true,
        person_decisions_enabled: true,
        bridge_decisions_enabled: true,
    };
    let mut ledger = PermitLedger::default();
    let inside = format!("cd '{}' &&", worktree.display());
    let cases = [
        ("staged-diff", format!("{inside} git diff --staged"), true),
        ("commit", format!("{inside} git commit -m 'fixture'"), true),
        ("read", format!("{inside} cat notes"), true),
        ("write", format!("{inside} printf ok > nested"), true),
        ("symlink", format!("{inside} cat outside"), false),
        ("settings", format!("{inside} cat .git"), false),
        ("push", format!("{inside} git push"), false),
        (
            "skip-hooks",
            format!("{inside} git commit --no-verify"),
            false,
        ),
        ("outside", format!("cat '{}/notes'", root.display()), false),
        ("relative", "cat notes".into(), false),
        ("unknown", format!("{inside} cargo build"), false),
    ];
    for (request, prompt, allowed) in cases {
        let key = RequestKey {
            environment: scope.environment.clone(),
            thread: scope.thread.clone(),
            request: request.into(),
        };
        ledger
            .register(PendingRequest {
                key: key.clone(),
                scope: scope.clone(),
                revision: 1,
                opened_at_ms: 100,
                expires_at_ms: 200,
                provider_can_respond: true,
                kind: RequestKind::Approval {
                    prompt: Some(prompt),
                    reason: None,
                    offered: None,
                },
            })
            .expect("provider request");
        let receipt = ledger.decide(
            Caller::Bridge(&scope),
            &lane,
            Attempt {
                key: &key,
                scope: &scope,
                revision: 1,
                action: Action::Automatic,
            },
            101,
            Some(&policy),
        );
        let (decision, basis) = if allowed {
            (Decision::Accept, Basis::CommandAllowed)
        } else {
            (Decision::Decline, Basis::CommandDenied)
        };
        assert_eq!(
            receipt.outcome,
            Outcome::Resolved { decision, basis },
            "{request}"
        );
    }
}
