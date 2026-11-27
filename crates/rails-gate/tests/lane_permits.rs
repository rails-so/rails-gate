use std::path::Path;

use rails_gate::lane_permits::{
    Action, Actor, Attempt, Basis, Binding, Caller, CommandPolicy, CommandVerdict, Decision,
    InteractionMode, LaneCommand, LiveLane, Outcome, PendingRequest, PermitLedger, PersonSession,
    Receipt, RegistrationError, Reject, RequestKey, RequestKind, RuntimeMode, Scope, ThreadRole,
};

const OPENED: u64 = 100;
const NOW: u64 = 110;
const EXPIRES: u64 = 200;
const REVISION: u64 = 7;
const APPROVER_SESSION: &str = "approver-session";

fn scope() -> Scope {
    Scope {
        tenant: "tenant".into(),
        person: "owner".into(),
        lane: "lane".into(),
        agent: "agent".into(),
        environment: "environment".into(),
        project: "project".into(),
        thread: "thread".into(),
        run: "run".into(),
    }
}

fn person() -> PersonSession<'static> {
    PersonSession {
        session_id: APPROVER_SESSION,
        tenant: "tenant",
        person: "owner",
        orchestration: true,
        writable: true,
        linked: false,
        thread_bound: false,
        max_runtime: RuntimeMode::FullAccess,
        max_interaction: InteractionMode::Default,
    }
}

fn lane(scope: &Scope) -> LiveLane<'_> {
    LiveLane {
        scope,
        role: ThreadRole::Lane,
        mode: RuntimeMode::ApprovalRequired,
        interaction: InteractionMode::Default,
        worktree: Path::new("/fixtures/lane-worktree"),
        project_root: Path::new("/fixtures/project"),
        active: true,
        person_decisions_enabled: true,
        bridge_decisions_enabled: true,
    }
}

fn approval(scope: &Scope, request: &str) -> PendingRequest {
    PendingRequest {
        key: RequestKey {
            environment: scope.environment.clone(),
            thread: scope.thread.clone(),
            request: request.into(),
        },
        scope: scope.clone(),
        revision: REVISION,
        opened_at_ms: OPENED,
        expires_at_ms: EXPIRES,
        provider_can_respond: true,
        kind: RequestKind::Approval {
            prompt: Some("cargo check".into()),
            reason: Some("Verify the lane build".into()),
            offered: None,
        },
    }
}

fn approval_offering(scope: &Scope, request: &str, decision: Decision) -> PendingRequest {
    let mut pending = approval(scope, request);
    let RequestKind::Approval { offered, .. } = &mut pending.kind else {
        unreachable!();
    };
    *offered = Some(vec![decision]);
    pending
}

fn register(ledger: &mut PermitLedger, request: PendingRequest) -> RequestKey {
    let key = request.key.clone();
    ledger.register(request).unwrap();
    key
}

fn attempt<'a>(key: &'a RequestKey, scope: &'a Scope, action: Action) -> Attempt<'a> {
    Attempt {
        key,
        scope,
        revision: REVISION,
        action,
    }
}

fn assert_hidden(
    ledger: &PermitLedger,
    caller: Caller<'_>,
    lane: &LiveLane<'_>,
    key: &RequestKey,
    now: u64,
) {
    assert!(!ledger.list(caller, lane, now).contains(&key));
    assert!(ledger.read(caller, lane, key, now).is_none());
}

#[test]
fn owner_lists_reads_and_selects_only_offered_decisions() {
    let scope = scope();
    let lane = lane(&scope);
    let session = person();
    let caller = Caller::Person(&session);
    let mut ledger = PermitLedger::default();
    let decline = register(&mut ledger, approval(&scope, "decline"));
    let session_key = register(
        &mut ledger,
        approval_offering(&scope, "session", Decision::AcceptForSession),
    );
    let allow = register(
        &mut ledger,
        approval_offering(&scope, "allow", Decision::Accept),
    );
    let foreign = register(
        &mut ledger,
        approval(
            &Scope {
                person: "another-owner".into(),
                ..scope.clone()
            },
            "foreign",
        ),
    );

    assert_eq!(
        ledger.list(caller, &lane, NOW),
        [&allow, &decline, &session_key]
    );
    assert!(ledger.read(caller, &lane, &foreign, NOW).is_none());
    let view = ledger.read(caller, &lane, &allow, NOW).unwrap();
    assert_eq!(view.key, &allow);
    assert_eq!(view.revision, REVISION);
    assert_eq!(view.prompt, Some("cargo check"));
    assert_eq!(view.reason, Some("Verify the lane build"));

    let not_offered = ledger.decide(
        caller,
        &lane,
        attempt(&allow, &scope, Action::Person(Decision::AcceptForSession)),
        NOW,
        None,
    );
    assert_eq!(
        not_offered.outcome,
        Outcome::Rejected(Reject::DecisionNotOffered)
    );

    for (now, key, decision) in [
        (NOW + 1, &allow, Decision::Accept),
        (NOW + 2, &decline, Decision::Decline),
        (NOW + 3, &session_key, Decision::AcceptForSession),
    ] {
        let action = Action::Person(decision);
        assert_eq!(
            ledger.decide(caller, &lane, attempt(key, &scope, action), now, None),
            Receipt {
                version: 1,
                evaluated_at_ms: now,
                actor: Actor::Person,
                action,
                approver_session: Some(APPROVER_SESSION.into()),
                binding: Some(Binding {
                    key: key.clone(),
                    scope: scope.clone(),
                    revision: REVISION,
                    expires_at_ms: EXPIRES,
                }),
                outcome: Outcome::Resolved {
                    decision,
                    basis: Basis::Person
                },
            }
        );
    }
    assert!(ledger.list(caller, &lane, NOW + 3).is_empty());
}

#[test]
fn wrong_credentials_cannot_read_or_decide_even_with_the_exact_payload() {
    let scope = scope();
    let lane = lane(&scope);
    let mut ledger = PermitLedger::default();
    let key = register(&mut ledger, approval(&scope, "request"));
    let wrong_person = PersonSession {
        person: "another-owner",
        ..person()
    };
    let wrong_tenant = PersonSession {
        tenant: "another-tenant",
        ..person()
    };
    let linked = PersonSession {
        linked: true,
        ..person()
    };
    let thread_bound = PersonSession {
        thread_bound: true,
        ..person()
    };
    let read_only = PersonSession {
        writable: false,
        ..person()
    };
    let non_orchestrator = PersonSession {
        orchestration: false,
        ..person()
    };
    let cases = [
        ("person", Caller::Person(&wrong_person)),
        ("tenant", Caller::Person(&wrong_tenant)),
        ("linked", Caller::Person(&linked)),
        ("thread-bound", Caller::Person(&thread_bound)),
        ("read-only", Caller::Person(&read_only)),
        ("non-orchestration", Caller::Person(&non_orchestrator)),
        ("agent", Caller::Agent),
        ("unauthenticated", Caller::Unauthenticated),
    ];

    for (offset, (label, caller)) in cases.into_iter().enumerate() {
        let now = NOW + offset as u64;
        assert_hidden(&ledger, caller, &lane, &key, now);
        let receipt = ledger.decide(
            caller,
            &lane,
            attempt(&key, &scope, Action::Person(Decision::Accept)),
            now,
            None,
        );
        assert_eq!(
            receipt.outcome,
            Outcome::Rejected(Reject::Unauthorized),
            "{label}"
        );
        assert_eq!(receipt.binding, None, "{label}");
        assert_eq!(receipt.approver_session, None, "{label}");
    }
    assert!(ledger
        .read(Caller::Person(&person()), &lane, &key, NOW + 8)
        .is_some());
}

#[test]
fn lane_agent_and_run_must_match_the_registered_target() {
    let scope = scope();
    let session = person();
    let caller = Caller::Person(&session);
    let mut ledger = PermitLedger::default();
    let key = register(&mut ledger, approval(&scope, "request"));

    for (now, other_scope) in [
        (
            NOW,
            Scope {
                lane: "another-lane".into(),
                ..scope.clone()
            },
        ),
        (
            NOW + 1,
            Scope {
                agent: "another-agent".into(),
                ..scope.clone()
            },
        ),
        (
            NOW + 2,
            Scope {
                run: "another-run".into(),
                ..scope.clone()
            },
        ),
    ] {
        let other_lane = lane(&other_scope);
        assert_hidden(&ledger, caller, &other_lane, &key, now);
        let receipt = ledger.decide(
            caller,
            &other_lane,
            attempt(&key, &other_scope, Action::Person(Decision::Decline)),
            now,
            None,
        );
        assert_eq!(
            receipt.outcome,
            Outcome::Rejected(Reject::ScopeMismatch),
            "{other_scope:?}"
        );
        assert_eq!(receipt.binding, None);
    }
    assert!(ledger.read(caller, &lane(&scope), &key, NOW + 3).is_some());
}

#[test]
fn spoofed_payload_cannot_retarget_or_revise_a_live_approval() {
    let scope = scope();
    let lane = lane(&scope);
    let session = person();
    let caller = Caller::Person(&session);
    let mut ledger = PermitLedger::default();
    let key = register(&mut ledger, approval(&scope, "request"));
    let forged_scope = Scope {
        run: "forged-run".into(),
        ..scope.clone()
    };
    let wrong_thread = RequestKey {
        thread: "forged-thread".into(),
        ..key.clone()
    };
    let wrong_environment = RequestKey {
        environment: "forged-environment".into(),
        ..key.clone()
    };
    let unknown_request = RequestKey {
        request: "unknown-request".into(),
        ..key.clone()
    };
    let action = Action::Person(Decision::Accept);

    for (offset, (payload, rejection)) in [
        (attempt(&key, &forged_scope, action), Reject::ScopeMismatch),
        (
            attempt(&wrong_thread, &scope, action),
            Reject::ScopeMismatch,
        ),
        (
            attempt(&wrong_environment, &scope, action),
            Reject::ScopeMismatch,
        ),
        (attempt(&unknown_request, &scope, action), Reject::NotFound),
        (
            Attempt {
                revision: REVISION + 1,
                ..attempt(&key, &scope, action)
            },
            Reject::StaleRevision,
        ),
        (
            attempt(&key, &scope, Action::Automatic),
            Reject::Unauthorized,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let receipt = ledger.decide(caller, &lane, payload, NOW + offset as u64, None);
        assert_eq!(receipt.outcome, Outcome::Rejected(rejection));
        if rejection != Reject::StaleRevision {
            assert_eq!(receipt.binding, None);
        }
    }
    assert_eq!(
        ledger.read(caller, &lane, &key, NOW + 6).unwrap().revision,
        REVISION
    );
}

#[test]
fn session_ceilings_block_writes_without_hiding_the_approval() {
    let scope = scope();
    let lane = LiveLane {
        mode: RuntimeMode::FullAccess,
        ..lane(&scope)
    };
    let limited_runtime = PersonSession {
        max_runtime: RuntimeMode::ApprovalRequired,
        ..person()
    };
    let limited_interaction = PersonSession {
        max_interaction: InteractionMode::Plan,
        ..person()
    };
    let mut ledger = PermitLedger::default();
    let key = register(&mut ledger, approval(&scope, "request"));
    let action = Action::Person(Decision::Accept);

    for (now, session) in [(NOW, &limited_runtime), (NOW + 1, &limited_interaction)] {
        let caller = Caller::Person(session);
        assert_eq!(ledger.list(caller, &lane, now), [&key]);
        assert!(ledger.read(caller, &lane, &key, now).is_some());
        let receipt = ledger.decide(caller, &lane, attempt(&key, &scope, action), now, None);
        assert_eq!(receipt.outcome, Outcome::Rejected(Reject::AboveCeiling));
    }
    let receipt = ledger.decide(
        Caller::Person(&person()),
        &lane,
        attempt(&key, &scope, action),
        NOW + 2,
        None,
    );
    assert_eq!(
        receipt.outcome,
        Outcome::Resolved {
            decision: Decision::Accept,
            basis: Basis::Person
        }
    );
}

#[test]
fn only_open_pending_approvals_can_be_read_or_resolved() {
    let scope = scope();
    let lane = lane(&scope);
    let session = person();
    let caller = Caller::Person(&session);
    let mut ledger = PermitLedger::default();
    let future = register(&mut ledger, approval(&scope, "future"));
    let closed = register(&mut ledger, approval(&scope, "closed"));
    let expired = register(&mut ledger, approval(&scope, "expired"));
    let unavailable = register(
        &mut ledger,
        PendingRequest {
            provider_can_respond: false,
            ..approval(&scope, "unavailable-provider")
        },
    );
    let other = register(
        &mut ledger,
        PendingRequest {
            kind: RequestKind::Other,
            ..approval(&scope, "non-approval")
        },
    );
    assert!(ledger.close(&closed, REVISION));

    for (now, key, rejection) in [
        (OPENED - 1, &future, Reject::NotYetOpen),
        (NOW, &closed, Reject::NotPending),
        (NOW + 1, &other, Reject::NotApproval),
        (EXPIRES - 1, &unavailable, Reject::ProviderUnavailable),
        (EXPIRES, &expired, Reject::Expired),
    ] {
        if rejection != Reject::ProviderUnavailable {
            assert_hidden(&ledger, caller, &lane, key, now);
        }
        let receipt = ledger.decide(
            caller,
            &lane,
            attempt(key, &scope, Action::Person(Decision::Accept)),
            now,
            None,
        );
        assert_eq!(receipt.outcome, Outcome::Rejected(rejection));
        if rejection == Reject::NotYetOpen {
            assert!(ledger.read(caller, &lane, key, OPENED).is_some());
        }
    }
    assert!(ledger.read(caller, &lane, &expired, NOW).is_none());
}

#[test]
fn receipts_are_deterministic_and_replays_cannot_replace_the_original_decision() {
    let scope = scope();
    let lane = lane(&scope);
    let session = person();
    let caller = Caller::Person(&session);
    let action = Action::Person(Decision::Accept);
    let mut ledger = PermitLedger::default();
    let mut independent = PermitLedger::default();
    let key = register(&mut ledger, approval(&scope, "request"));
    register(&mut independent, approval(&scope, "request"));
    let receipt = ledger.decide(caller, &lane, attempt(&key, &scope, action), NOW, None);
    let expected = independent.decide(caller, &lane, attempt(&key, &scope, action), NOW, None);
    assert_eq!(
        receipt.outcome,
        Outcome::Resolved {
            decision: Decision::Accept,
            basis: Basis::Person
        }
    );
    assert_eq!(receipt, expected);

    let replacement = PendingRequest {
        revision: REVISION + 1,
        ..approval(&scope, "request")
    };
    assert_eq!(
        ledger.register(replacement),
        Err(RegistrationError::DuplicateKey)
    );
    assert!(!ledger.close(&key, REVISION));
    for (now, decision) in [(NOW + 1, Decision::Accept), (NOW + 2, Decision::Decline)] {
        let replay = ledger.decide(
            caller,
            &lane,
            attempt(&key, &scope, Action::Person(decision)),
            now,
            None,
        );
        assert_eq!(replay.outcome, Outcome::Rejected(Reject::Replay));
        assert_eq!(replay.binding, expected.binding);
        assert_eq!(replay.evaluated_at_ms, now);
    }
    assert_hidden(&ledger, caller, &lane, &key, NOW + 2);
    assert_eq!(receipt, expected);
}

struct FixedVerdict(CommandVerdict);

#[cfg(target_os = "linux")]
mod durable {
    use super::*;
    use std::{
        fs,
        io::ErrorKind,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct StoreDir(PathBuf);

    impl StoreDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let parent =
                std::env::temp_dir().join(format!("rails-gate-{}-{id}", std::process::id()));
            fs::create_dir(&parent).unwrap();
            Self(parent)
        }

        fn path(&self) -> PathBuf {
            self.0.join("ledger")
        }
    }

    impl Drop for StoreDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn restart_preserves_receipt_and_rejects_replay_rollback_and_expiry_extension() {
        let directory = StoreDir::new();
        let path = directory.path();
        let scope = scope();
        let lane = lane(&scope);
        let session = person();
        let caller = Caller::Person(&session);
        let action = Action::Person(Decision::AcceptForSession);
        let mut ledger = PermitLedger::create_durable(&path).unwrap();
        let key = register(&mut ledger, approval(&scope, "resolved"));
        let pending = register(&mut ledger, approval(&scope, "pending"));
        let closed = register(&mut ledger, approval(&scope, "closed"));
        assert!(ledger.close(&closed, REVISION));
        let original = ledger.decide(caller, &lane, attempt(&key, &scope, action), NOW, None);
        assert_eq!(
            original.outcome,
            Outcome::Resolved {
                decision: Decision::AcceptForSession,
                basis: Basis::Person
            }
        );
        assert_eq!(original.approver_session, None);
        drop(ledger);

        let disk = fs::read_to_string(path.join("state")).unwrap();
        for sensitive_fixture in ["cargo check", "Verify the lane build", APPROVER_SESSION] {
            assert!(!disk.contains(sensitive_fixture));
        }
        fs::write(path.join("state.next"), "interrupted staging write").unwrap();
        let mut ledger = PermitLedger::open_durable(&path).unwrap();
        assert_eq!(ledger.resolution_receipt(&key), Ok(Some(original.clone())));
        assert_eq!(
            ledger.register(approval(&scope, "resolved")),
            Err(RegistrationError::DuplicateKey)
        );
        assert_eq!(
            ledger.register(approval(&scope, "closed")),
            Err(RegistrationError::DuplicateKey)
        );
        assert_eq!(
            ledger.register(PendingRequest {
                expires_at_ms: EXPIRES + 100,
                ..approval(&scope, "pending")
            }),
            Err(RegistrationError::DuplicateKey)
        );
        assert_eq!(register(&mut ledger, approval(&scope, "pending")), pending);
        let rollback = ledger.decide(
            caller,
            &lane,
            attempt(&pending, &scope, action),
            NOW - 1,
            None,
        );
        assert_eq!(rollback.outcome, Outcome::Rejected(Reject::ClockRollback));
        let replay = ledger.decide(
            caller,
            &lane,
            attempt(&key, &scope, Action::Person(Decision::Decline)),
            NOW,
            None,
        );
        assert_eq!(replay.outcome, Outcome::Rejected(Reject::Replay));
        assert_hidden(&ledger, caller, &lane, &pending, EXPIRES);
        drop(ledger);

        let mut ledger = PermitLedger::open_durable(&path).unwrap();
        for request in ["pending", "closed"] {
            let extended = PendingRequest {
                expires_at_ms: EXPIRES + 100,
                ..approval(&scope, request)
            };
            assert_eq!(
                ledger.register(extended),
                Err(RegistrationError::DuplicateKey)
            );
        }
        assert_eq!(
            ledger.register(approval(&scope, "new-expired")),
            Err(RegistrationError::Expired)
        );
        let replay = ledger.decide(caller, &lane, attempt(&key, &scope, action), EXPIRES, None);
        assert_eq!(replay.outcome, Outcome::Rejected(Reject::Replay));
        assert_eq!(ledger.resolution_receipt(&key), Ok(Some(original)));
    }

    #[test]
    fn same_store_excludes_other_openers_and_never_overwrites_a_corrupt_snapshot() {
        let directory = StoreDir::new();
        let path = directory.path();
        let scope = scope();
        let mut ledger = PermitLedger::create_durable(&path).unwrap();
        let key = register(&mut ledger, approval(&scope, "request"));
        std::thread::scope(|threads| {
            threads
                .spawn(|| {
                    assert_eq!(
                        PermitLedger::open_durable(&path).err().unwrap().kind(),
                        ErrorKind::WouldBlock
                    );
                })
                .join()
                .unwrap();
        });
        let state = path.join("state");
        let mut corrupt = fs::read(&state).unwrap();
        let end = corrupt.len() - 2;
        corrupt[end] ^= 1;
        fs::write(&state, &corrupt).unwrap();
        let decision = ledger.decide(
            Caller::Person(&person()),
            &lane(&scope),
            attempt(&key, &scope, Action::Person(Decision::Accept)),
            NOW,
            None,
        );
        assert_eq!(
            decision.outcome,
            Outcome::Rejected(Reject::StoreUnavailable)
        );
        drop(ledger);
        assert_eq!(
            PermitLedger::open_durable(&path).err().unwrap().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(
            PermitLedger::create_durable(&path).err().unwrap().kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&state).unwrap(), corrupt);
    }

    #[test]
    fn failed_write_cannot_return_a_resolution() {
        let directory = StoreDir::new();
        let path = directory.path();
        let scope = scope();
        let lane = lane(&scope);
        let session = person();
        let caller = Caller::Person(&session);
        let mut ledger = PermitLedger::create_durable(&path).unwrap();
        let key = register(&mut ledger, approval(&scope, "request"));
        let action = Action::Person(Decision::Accept);
        assert_eq!(ledger.list(caller, &lane, NOW), [&key]);
        fs::create_dir(path.join("state.next")).unwrap();
        let failed = ledger.decide(caller, &lane, attempt(&key, &scope, action), NOW, None);
        assert_eq!(failed.outcome, Outcome::Rejected(Reject::StoreUnavailable));
        assert_eq!(
            ledger.resolution_receipt(&key),
            Err(Reject::StoreUnavailable)
        );
        drop(ledger);
        assert!(PermitLedger::open_durable(&path).is_err());
        fs::remove_dir(path.join("state.next")).unwrap();
        let mut ledger = PermitLedger::open_durable(&path).unwrap();
        assert_eq!(ledger.resolution_receipt(&key), Ok(None));
        register(&mut ledger, approval(&scope, "request"));
        let recovered = ledger.decide(caller, &lane, attempt(&key, &scope, action), NOW, None);
        assert_eq!(
            recovered.outcome,
            Outcome::Resolved {
                decision: Decision::Accept,
                basis: Basis::Person
            }
        );
    }
}

impl CommandPolicy for FixedVerdict {
    fn evaluate(&self, _: LaneCommand<'_>) -> CommandVerdict {
        self.0
    }
}

#[test]
fn automatic_receipts_distinguish_command_verdicts_from_safety_fallbacks() {
    let scope = scope();
    let caller = Caller::Bridge(&scope);
    let allow = FixedVerdict(CommandVerdict::Allow);
    let deny = FixedVerdict(CommandVerdict::Deny);
    let mut ledger = PermitLedger::default();
    let mut blank_prompt = approval(&scope, "missing-prompt");
    blank_prompt.kind = RequestKind::Approval {
        prompt: Some(" \t".into()),
        reason: None,
        offered: None,
    };

    let cases: [(_, _, Option<&dyn CommandPolicy>, _, _); 5] = [
        (
            approval(&scope, "allowed"),
            lane(&scope),
            Some(&allow),
            Decision::Accept,
            Basis::CommandAllowed,
        ),
        (
            approval(&scope, "denied"),
            lane(&scope),
            Some(&deny),
            Decision::Decline,
            Basis::CommandDenied,
        ),
        (
            blank_prompt,
            lane(&scope),
            None,
            Decision::Decline,
            Basis::MissingPrompt,
        ),
        (
            approval(&scope, "missing-workspace"),
            LiveLane {
                worktree: Path::new(""),
                ..lane(&scope)
            },
            None,
            Decision::Decline,
            Basis::MissingWorkspace,
        ),
        (
            approval(&scope, "wide-runtime"),
            LiveLane {
                mode: RuntimeMode::Auto,
                ..lane(&scope)
            },
            None,
            Decision::Decline,
            Basis::WideRuntime,
        ),
    ];
    for (offset, (request, lane, policy, decision, basis)) in cases.into_iter().enumerate() {
        let key = register(&mut ledger, request);
        let receipt = ledger.decide(
            caller,
            &lane,
            attempt(&key, &scope, Action::Automatic),
            NOW + offset as u64,
            policy,
        );
        assert_eq!(
            receipt.outcome,
            Outcome::Resolved { decision, basis },
            "{key:?}"
        );
        assert_eq!(receipt.actor, Actor::Bridge);
        assert_eq!(receipt.approver_session, None);
        assert_eq!(receipt.binding.unwrap().key, key);
    }
}

#[test]
fn automatic_requires_both_decision_flags_and_an_available_policy() {
    let scope = scope();
    let caller = Caller::Bridge(&scope);
    let mut ledger = PermitLedger::default();
    let key = register(&mut ledger, approval(&scope, "request"));
    let allow = FixedVerdict(CommandVerdict::Allow);
    let unavailable = FixedVerdict(CommandVerdict::Unavailable);

    for (now, disabled_lane) in [
        (
            NOW,
            LiveLane {
                person_decisions_enabled: false,
                ..lane(&scope)
            },
        ),
        (
            NOW + 1,
            LiveLane {
                bridge_decisions_enabled: false,
                ..lane(&scope)
            },
        ),
    ] {
        let receipt = ledger.decide(
            caller,
            &disabled_lane,
            attempt(&key, &scope, Action::Automatic),
            now,
            Some(&allow),
        );
        assert_eq!(receipt.outcome, Outcome::Rejected(Reject::Disabled));
        assert_eq!(receipt.binding, None);
    }

    let lane = lane(&scope);
    for (now, policy) in [
        (NOW + 2, None),
        (NOW + 3, Some(&unavailable as &dyn CommandPolicy)),
    ] {
        let receipt = ledger.decide(
            caller,
            &lane,
            attempt(&key, &scope, Action::Automatic),
            now,
            policy,
        );
        assert_eq!(
            receipt.outcome,
            Outcome::Rejected(Reject::PolicyUnavailable)
        );
        assert!(ledger
            .read(Caller::Person(&person()), &lane, &key, now)
            .is_some());
    }
    let receipt = ledger.decide(
        caller,
        &lane,
        attempt(&key, &scope, Action::Automatic),
        NOW + 4,
        Some(&allow),
    );
    assert_eq!(
        receipt.outcome,
        Outcome::Resolved {
            decision: Decision::Accept,
            basis: Basis::CommandAllowed
        }
    );
}
