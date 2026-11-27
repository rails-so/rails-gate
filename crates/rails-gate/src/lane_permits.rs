use std::{
    collections::HashMap,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scope {
    pub tenant: String,
    pub person: String,
    pub lane: String,
    pub agent: String,
    pub environment: String,
    pub project: String,
    pub thread: String,
    pub run: String,
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && !value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
}

impl Scope {
    fn valid(&self) -> bool {
        [
            &self.tenant,
            &self.person,
            &self.lane,
            &self.agent,
            &self.environment,
            &self.project,
            &self.thread,
            &self.run,
        ]
        .into_iter()
        .all(|value| valid_id(value))
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RequestKey {
    pub environment: String,
    pub thread: String,
    pub request: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreadRole {
    Lane,
    Home,
    Office,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RuntimeMode {
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum InteractionMode {
    Plan,
    Default,
}

#[derive(Debug)]
pub struct LiveLane<'a> {
    pub scope: &'a Scope,
    pub role: ThreadRole,
    pub mode: RuntimeMode,
    pub interaction: InteractionMode,
    pub worktree: &'a Path,
    pub project_root: &'a Path,
    pub active: bool,
    pub person_decisions_enabled: bool,
    pub bridge_decisions_enabled: bool,
}

#[derive(Debug)]
pub struct PersonSession<'a> {
    pub tenant: &'a str,
    pub person: &'a str,
    pub session_id: &'a str,
    pub orchestration: bool,
    pub writable: bool,
    pub linked: bool,
    pub thread_bound: bool,
    pub max_runtime: RuntimeMode,
    pub max_interaction: InteractionMode,
}

#[derive(Clone, Copy, Debug)]
pub enum Caller<'a> {
    Person(&'a PersonSession<'a>),
    Bridge(&'a Scope),
    Agent,
    Unauthenticated,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Actor {
    Person,
    Bridge,
    Agent,
    Unauthenticated,
}

impl Caller<'_> {
    fn actor(self) -> Actor {
        match self {
            Self::Person(_) => Actor::Person,
            Self::Bridge(_) => Actor::Bridge,
            Self::Agent => Actor::Agent,
            Self::Unauthenticated => Actor::Unauthenticated,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Accept,
    Decline,
    AcceptForSession,
}

const DEFAULT_OFFERED: [Decision; 3] = [
    Decision::Accept,
    Decision::Decline,
    Decision::AcceptForSession,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Person(Decision),
    Automatic,
}

#[derive(Debug)]
pub struct Attempt<'a> {
    pub key: &'a RequestKey,
    pub scope: &'a Scope,
    pub revision: u64,
    pub action: Action,
}

pub enum RequestKind {
    Approval {
        prompt: Option<String>,
        reason: Option<String>,
        offered: Option<Vec<Decision>>,
    },
    Other,
}

pub struct PendingRequest {
    pub key: RequestKey,
    pub scope: Scope,
    pub revision: u64,
    pub opened_at_ms: u64,
    pub expires_at_ms: u64,
    pub provider_can_respond: bool,
    pub kind: RequestKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Status {
    Pending,
    Closed,
    Resolved(Decision),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    Unauthorized,
    Disabled,
    ScopeMismatch,
    NotFound,
    NotApproval,
    NotLane,
    NotPending,
    StaleRevision,
    NotYetOpen,
    Expired,
    Replay,
    DecisionNotOffered,
    AboveCeiling,
    ProviderUnavailable,
    PolicyUnavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Basis {
    Person,
    CommandAllowed,
    CommandDenied,
    MissingPrompt,
    MissingWorkspace,
    WideRuntime,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Resolved { decision: Decision, basis: Basis },
    Rejected(Reject),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Binding {
    pub key: RequestKey,
    pub scope: Scope,
    pub revision: u64,
    pub expires_at_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub version: u8,
    pub evaluated_at_ms: u64,
    pub actor: Actor,
    pub approver_session: Option<String>,
    pub action: Action,
    pub binding: Option<Binding>,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandVerdict {
    Allow,
    Deny,
    Unavailable,
}

pub struct LaneCommand<'a> {
    pub prompt: &'a str,
    pub mode: RuntimeMode,
    pub worktree: &'a Path,
    pub project_root: &'a Path,
}

pub trait CommandPolicy {
    fn evaluate(&self, command: LaneCommand<'_>) -> CommandVerdict;
}

pub struct ApprovalView<'a> {
    pub key: &'a RequestKey,
    pub revision: u64,
    pub prompt: Option<&'a str>,
    pub reason: Option<&'a str>,
}

struct Entry {
    request: PendingRequest,
    status: Status,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationError {
    InvalidRecord,
    DuplicateKey,
}

#[derive(Default)]
pub struct PermitLedger {
    requests: HashMap<RequestKey, Entry>,
    latest_ms: AtomicU64,
}

impl PermitLedger {
    fn effective_time(&self, now_ms: u64) -> u64 {
        self.latest_ms
            .fetch_max(now_ms, Ordering::Relaxed)
            .max(now_ms)
    }

    pub fn register(&mut self, request: PendingRequest) -> Result<(), RegistrationError> {
        let key = &request.key;
        if !request.scope.valid()
            || key.environment != request.scope.environment
            || key.thread != request.scope.thread
            || !valid_id(&key.request)
            || request.revision == 0
            || request.opened_at_ms >= request.expires_at_ms
        {
            return Err(RegistrationError::InvalidRecord);
        }
        match self.requests.entry(key.clone()) {
            std::collections::hash_map::Entry::Occupied(_) => Err(RegistrationError::DuplicateKey),
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(Entry {
                    request,
                    status: Status::Pending,
                });
                Ok(())
            }
        }
    }

    pub fn close(&mut self, key: &RequestKey, revision: u64) -> bool {
        let Some(entry) = self.requests.get_mut(key) else {
            return false;
        };
        if entry.request.revision != revision || entry.status != Status::Pending {
            return false;
        }
        entry.status = Status::Closed;
        true
    }

    pub fn list<'a>(
        &'a self,
        caller: Caller<'_>,
        lane: &LiveLane<'_>,
        now_ms: u64,
    ) -> Vec<&'a RequestKey> {
        let now_ms = self.effective_time(now_ms);
        let mut keys: Vec<_> = self
            .requests
            .values()
            .filter(|entry| visible(entry, caller, lane, now_ms).is_ok())
            .map(|entry| &entry.request.key)
            .collect();
        keys.sort_unstable_by(|left, right| left.request.cmp(&right.request));
        keys
    }

    pub fn read<'a>(
        &'a self,
        caller: Caller<'_>,
        lane: &LiveLane<'_>,
        key: &RequestKey,
        now_ms: u64,
    ) -> Option<ApprovalView<'a>> {
        let now_ms = self.effective_time(now_ms);
        let entry = self.requests.get(key)?;
        visible(entry, caller, lane, now_ms).ok()?;
        let RequestKind::Approval { prompt, reason, .. } = &entry.request.kind else {
            return None;
        };
        Some(ApprovalView {
            key: &entry.request.key,
            revision: entry.request.revision,
            prompt: prompt.as_deref(),
            reason: reason.as_deref(),
        })
    }

    pub fn decide(
        &mut self,
        caller: Caller<'_>,
        lane: &LiveLane<'_>,
        attempt: Attempt<'_>,
        now_ms: u64,
        policy: Option<&dyn CommandPolicy>,
    ) -> Receipt {
        let now_ms = self.effective_time(now_ms);
        let mut receipt = Receipt {
            version: 1,
            evaluated_at_ms: now_ms,
            actor: caller.actor(),
            approver_session: None,
            action: attempt.action,
            binding: None,
            outcome: Outcome::Rejected(Reject::Unauthorized),
        };
        receipt.outcome = match self.resolve(caller, lane, &attempt, now_ms, policy, &mut receipt) {
            Ok((decision, basis)) => Outcome::Resolved { decision, basis },
            Err(reject) => Outcome::Rejected(reject),
        };
        receipt
    }

    fn resolve(
        &mut self,
        caller: Caller<'_>,
        lane: &LiveLane<'_>,
        attempt: &Attempt<'_>,
        now_ms: u64,
        policy: Option<&dyn CommandPolicy>,
        receipt: &mut Receipt,
    ) -> Result<(Decision, Basis), Reject> {
        authorize(caller, lane)?;
        if !matches!(
            (caller, attempt.action),
            (Caller::Person(_), Action::Person(_)) | (Caller::Bridge(_), Action::Automatic)
        ) {
            return Err(Reject::Unauthorized);
        }
        if attempt.scope != lane.scope
            || attempt.key.environment != lane.scope.environment
            || attempt.key.thread != lane.scope.thread
        {
            return Err(Reject::ScopeMismatch);
        }
        if let Caller::Person(session) = caller {
            receipt.approver_session = Some(session.session_id.to_owned());
            if lane.mode > session.max_runtime || lane.interaction > session.max_interaction {
                return Err(Reject::AboveCeiling);
            }
        }
        let entry = self.requests.get_mut(attempt.key).ok_or(Reject::NotFound)?;
        if &entry.request.scope != lane.scope {
            return Err(Reject::ScopeMismatch);
        }
        receipt.binding = Some(Binding {
            key: entry.request.key.clone(),
            scope: entry.request.scope.clone(),
            revision: entry.request.revision,
            expires_at_ms: entry.request.expires_at_ms,
        });
        if attempt.revision != entry.request.revision {
            return Err(Reject::StaleRevision);
        }
        check_open(entry, now_ms)?;
        let RequestKind::Approval {
            prompt, offered, ..
        } = &entry.request.kind
        else {
            return Err(Reject::NotApproval);
        };
        if !entry.request.provider_can_respond {
            return Err(Reject::ProviderUnavailable);
        }
        let (decision, basis) = match attempt.action {
            Action::Person(decision) => (decision, Basis::Person),
            Action::Automatic => automatic(lane, prompt.as_deref(), policy)?,
        };
        if !offered
            .as_deref()
            .unwrap_or(&DEFAULT_OFFERED)
            .contains(&decision)
        {
            return Err(Reject::DecisionNotOffered);
        }
        entry.status = Status::Resolved(decision);
        Ok((decision, basis))
    }
}

fn visible(
    entry: &Entry,
    caller: Caller<'_>,
    lane: &LiveLane<'_>,
    now_ms: u64,
) -> Result<(), Reject> {
    authorize(caller, lane)?;
    if &entry.request.scope != lane.scope {
        return Err(Reject::ScopeMismatch);
    }
    if !matches!(entry.request.kind, RequestKind::Approval { .. }) {
        return Err(Reject::NotApproval);
    }
    check_open(entry, now_ms)
}

fn authorize(caller: Caller<'_>, lane: &LiveLane<'_>) -> Result<(), Reject> {
    match caller {
        Caller::Person(session)
            if session.orchestration
                && session.writable
                && !session.linked
                && !session.thread_bound
                && valid_id(session.session_id)
                && session.tenant == lane.scope.tenant
                && session.person == lane.scope.person =>
        {
            if !lane.person_decisions_enabled {
                return Err(Reject::Disabled);
            }
        }
        Caller::Bridge(binding) if binding == lane.scope => {
            if !lane.person_decisions_enabled || !lane.bridge_decisions_enabled {
                return Err(Reject::Disabled);
            }
        }
        _ => return Err(Reject::Unauthorized),
    }
    if !lane.active || lane.role != ThreadRole::Lane {
        return Err(Reject::NotLane);
    }
    Ok(())
}

fn check_open(entry: &Entry, now_ms: u64) -> Result<(), Reject> {
    match entry.status {
        Status::Resolved(_) => return Err(Reject::Replay),
        Status::Closed => return Err(Reject::NotPending),
        Status::Pending => {}
    }
    if now_ms < entry.request.opened_at_ms {
        return Err(Reject::NotYetOpen);
    }
    if now_ms >= entry.request.expires_at_ms {
        return Err(Reject::Expired);
    }
    Ok(())
}

fn automatic(
    lane: &LiveLane<'_>,
    prompt: Option<&str>,
    policy: Option<&dyn CommandPolicy>,
) -> Result<(Decision, Basis), Reject> {
    if matches!(lane.mode, RuntimeMode::Auto | RuntimeMode::FullAccess) {
        return Ok((Decision::Decline, Basis::WideRuntime));
    }
    if !lane.worktree.is_absolute() || !lane.project_root.is_absolute() {
        return Ok((Decision::Decline, Basis::MissingWorkspace));
    }
    let Some(prompt) = prompt.filter(|value| !value.trim().is_empty()) else {
        return Ok((Decision::Decline, Basis::MissingPrompt));
    };
    let policy = policy.ok_or(Reject::PolicyUnavailable)?;
    match policy.evaluate(LaneCommand {
        prompt,
        mode: lane.mode,
        worktree: lane.worktree,
        project_root: lane.project_root,
    }) {
        CommandVerdict::Allow => Ok((Decision::Accept, Basis::CommandAllowed)),
        CommandVerdict::Deny => Ok((Decision::Decline, Basis::CommandDenied)),
        CommandVerdict::Unavailable => Err(Reject::PolicyUnavailable),
    }
}
