use std::{
    collections::{btree_map::Entry, BTreeMap},
    fmt::Write as _,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use super::{
    valid_id, Action, Actor, Basis, Binding, Decision, Outcome, PendingRequest, Receipt,
    RegistrationError, Reject, RequestKey, Scope,
};

const STATE: &str = "state";
const STAGING: &str = "state.next";
const FORMAT: &str = "rails-gate-permits-v1";
const LIMIT: u64 = 16 * 1024 * 1024;

enum Record {
    Pending { binding: Binding, opened_at_ms: u64 },
    Closed { expires_at_ms: u64 },
    Resolved(Receipt),
    Retired,
}

#[derive(Default)]
struct Snapshot {
    latest_ms: u64,
    records: BTreeMap<RequestKey, Record>,
}

pub(super) struct Store {
    path: PathBuf,
    lock: File,
    snapshot: Snapshot,
    saved: Option<Vec<u8>>,
    failed: bool,
}

impl Store {
    pub(super) fn create(path: &Path) -> io::Result<Self> {
        let path = fs::canonicalize(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?
        .join(path.file_name().ok_or_else(invalid)?);
        DirBuilder::new().mode(0o700).create(&path)?;
        let mut store = Self::lock(&path)?;
        store.persist()?;
        File::open(path.parent().ok_or_else(invalid)?)?.sync_all()?;
        Ok(store)
    }

    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let mut store = Self::lock(path)?;
        let bytes = read_state(&store.path.join(STATE))?;
        store.snapshot = Snapshot::decode(&bytes)?;
        store.saved = Some(bytes);
        match fs::remove_file(store.path.join(STAGING)) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        store.persist()?;
        Ok(store)
    }

    fn lock(path: &Path) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
            return Err(invalid());
        }
        let path = fs::canonicalize(path)?;
        let lock = File::open(&path)?;
        lock.try_lock().map_err(io::Error::from)?;
        Ok(Self {
            path,
            lock,
            snapshot: Snapshot::default(),
            saved: None,
            failed: false,
        })
    }

    pub(super) fn failed(&self) -> bool {
        self.failed
    }

    pub(super) fn advance(&mut self, now_ms: u64) -> Result<(), Reject> {
        if now_ms < self.snapshot.latest_ms {
            return Err(Reject::ClockRollback);
        }
        if now_ms == self.snapshot.latest_ms {
            return self.verify();
        }
        self.snapshot.latest_ms = now_ms;
        for record in self.snapshot.records.values_mut() {
            let expiry = match record {
                Record::Pending { binding, .. } => binding.expires_at_ms,
                Record::Closed { expires_at_ms } => *expires_at_ms,
                Record::Resolved(_) | Record::Retired => continue,
            };
            if expiry <= now_ms {
                *record = Record::Retired;
            }
        }
        self.commit()
    }

    pub(super) fn register(&mut self, request: &PendingRequest) -> Result<(), RegistrationError> {
        let binding = Binding {
            key: request.key.clone(),
            scope: request.scope.clone(),
            revision: request.revision,
            expires_at_ms: request.expires_at_ms,
        };
        match self.snapshot.records.entry(request.key.clone()) {
            Entry::Occupied(record) => match record.get() {
                Record::Pending {
                    binding: saved,
                    opened_at_ms,
                } if saved == &binding && *opened_at_ms == request.opened_at_ms => self
                    .verify()
                    .map_err(|_| RegistrationError::StoreUnavailable),
                _ => Err(RegistrationError::DuplicateKey),
            },
            Entry::Vacant(record) => {
                if request.expires_at_ms <= self.snapshot.latest_ms {
                    return Err(RegistrationError::Expired);
                }
                record.insert(Record::Pending {
                    binding,
                    opened_at_ms: request.opened_at_ms,
                });
                self.commit()
                    .map_err(|_| RegistrationError::StoreUnavailable)
            }
        }
    }

    pub(super) fn receipt(&self, key: &RequestKey) -> Option<&Receipt> {
        match self.snapshot.records.get(key)? {
            Record::Resolved(receipt) => Some(receipt),
            _ => None,
        }
    }

    pub(super) fn close(&mut self, key: &RequestKey) -> bool {
        let Some(record) = self.snapshot.records.get_mut(key) else {
            return false;
        };
        let Record::Pending { binding, .. } = record else {
            return false;
        };
        *record = Record::Closed {
            expires_at_ms: binding.expires_at_ms,
        };
        self.commit().is_ok()
    }

    pub(super) fn resolve(&mut self, receipt: &Receipt) -> Result<(), Reject> {
        let binding = receipt.binding.as_ref().ok_or(Reject::StoreUnavailable)?;
        let record = self
            .snapshot
            .records
            .get_mut(&binding.key)
            .ok_or(Reject::StoreUnavailable)?;
        match record {
            Record::Pending { binding: saved, .. } if saved == binding => (),
            Record::Resolved(_) => return Err(Reject::Replay),
            _ => return Err(Reject::StoreUnavailable),
        }
        *record = Record::Resolved(receipt.clone());
        self.commit()
    }

    fn commit(&mut self) -> Result<(), Reject> {
        self.persist().map_err(|_| {
            self.failed = true;
            Reject::StoreUnavailable
        })
    }

    pub(super) fn verify(&mut self) -> Result<(), Reject> {
        self.check_saved().map_err(|_| {
            self.failed = true;
            Reject::StoreUnavailable
        })
    }

    fn check_saved(&self) -> io::Result<()> {
        let held = self.lock.metadata()?;
        let named = fs::symlink_metadata(&self.path)?;
        if held.ino() != named.ino() || held.dev() != named.dev() || named.mode() & 0o077 != 0 {
            return Err(invalid());
        }
        if let Some(saved) = &self.saved {
            if &read_state(&self.path.join(STATE))? != saved {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn persist(&mut self) -> io::Result<()> {
        self.check_saved()?;
        let bytes = self.snapshot.encode();
        if bytes.len() as u64 > LIMIT {
            return Err(invalid());
        }
        let staging = self.path.join(STAGING);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staging)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(staging, self.path.join(STATE))?;
        self.lock.sync_all()?;
        self.saved = Some(bytes);
        Ok(())
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid lane permit store")
}

fn read_state(path: &Path) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.mode() & 0o077 != 0 || metadata.nlink() != 1 {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    Ok(bytes)
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

impl Snapshot {
    fn encode(&self) -> Vec<u8> {
        let mut body = format!("{FORMAT}\t{}\n", self.latest_ms);
        for (key, record) in &self.records {
            write!(body, "{}\t{}\t{}", key.environment, key.thread, key.request).unwrap();
            match record {
                Record::Pending {
                    binding,
                    opened_at_ms,
                } => {
                    write!(body, "\tP\t{opened_at_ms}").unwrap();
                    write_binding(&mut body, binding);
                }
                Record::Closed { expires_at_ms } => write!(body, "\tC\t{expires_at_ms}").unwrap(),
                Record::Resolved(receipt) => {
                    let Outcome::Resolved { decision, basis } = receipt.outcome else {
                        unreachable!()
                    };
                    write!(
                        body,
                        "\tR\t{}\t{}\t{}",
                        receipt.evaluated_at_ms,
                        decision_token(decision),
                        basis_token(basis)
                    )
                    .unwrap();
                    write_binding(
                        &mut body,
                        receipt.binding.as_ref().expect("resolution binding"),
                    );
                }
                Record::Retired => body.push_str("\tX"),
            }
            body.push('\n');
        }
        let mut bytes = format!("{:08x}\n", checksum(body.as_bytes())).into_bytes();
        bytes.extend(body.into_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
        let (integrity, body) = text.split_once('\n').ok_or_else(invalid)?;
        if integrity.len() != 8
            || u32::from_str_radix(integrity, 16).ok() != Some(checksum(body.as_bytes()))
        {
            return Err(invalid());
        }
        let mut lines = body.strip_suffix('\n').ok_or_else(invalid)?.split('\n');
        let (version, time) = lines
            .next()
            .and_then(|line| line.split_once('\t'))
            .ok_or_else(invalid)?;
        if version != FORMAT {
            return Err(invalid());
        }
        let latest_ms = time.parse().map_err(|_| invalid())?;
        let mut records = BTreeMap::new();
        for line in lines {
            let mut fields = line.split('\t');
            let key = RequestKey {
                environment: id(&mut fields)?,
                thread: id(&mut fields)?,
                request: id(&mut fields)?,
            };
            let record = match fields.next() {
                Some("P") => {
                    let opened_at_ms = timestamp(&mut fields)?;
                    let binding = read_binding(&mut fields, &key)?;
                    if opened_at_ms >= binding.expires_at_ms || binding.expires_at_ms <= latest_ms {
                        return Err(invalid());
                    }
                    Record::Pending {
                        binding,
                        opened_at_ms,
                    }
                }
                Some("C") => {
                    let expires_at_ms = timestamp(&mut fields)?;
                    if expires_at_ms <= latest_ms {
                        return Err(invalid());
                    }
                    Record::Closed { expires_at_ms }
                }
                Some("R") => Record::Resolved(read_receipt(&mut fields, &key, latest_ms)?),
                Some("X") => Record::Retired,
                _ => return Err(invalid()),
            };
            if fields.next().is_some() || records.insert(key, record).is_some() {
                return Err(invalid());
            }
        }
        Ok(Self { latest_ms, records })
    }
}

fn id(fields: &mut std::str::Split<'_, char>) -> io::Result<String> {
    fields
        .next()
        .filter(|value| valid_id(value))
        .map(str::to_owned)
        .ok_or_else(invalid)
}

fn timestamp(fields: &mut std::str::Split<'_, char>) -> io::Result<u64> {
    fields
        .next()
        .and_then(|value| value.parse().ok())
        .ok_or_else(invalid)
}

fn write_binding(body: &mut String, binding: &Binding) {
    let scope = &binding.scope;
    write!(
        body,
        "\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        scope.tenant,
        scope.person,
        scope.lane,
        scope.agent,
        scope.project,
        scope.run,
        binding.revision,
        binding.expires_at_ms
    )
    .unwrap();
}

fn read_binding(fields: &mut std::str::Split<'_, char>, key: &RequestKey) -> io::Result<Binding> {
    let scope = Scope {
        tenant: id(fields)?,
        person: id(fields)?,
        lane: id(fields)?,
        agent: id(fields)?,
        project: id(fields)?,
        run: id(fields)?,
        environment: key.environment.clone(),
        thread: key.thread.clone(),
    };
    let revision = timestamp(fields)?;
    let expires_at_ms = timestamp(fields)?;
    if revision == 0 {
        return Err(invalid());
    }
    Ok(Binding {
        key: key.clone(),
        scope,
        revision,
        expires_at_ms,
    })
}

fn decision_token(decision: Decision) -> &'static str {
    match decision {
        Decision::Accept => "accept",
        Decision::Decline => "decline",
        Decision::AcceptForSession => "session",
    }
}

fn basis_token(basis: Basis) -> &'static str {
    match basis {
        Basis::Person => "person",
        Basis::CommandAllowed => "allowed",
        Basis::CommandDenied => "denied",
        Basis::MissingPrompt => "missing-prompt",
        Basis::MissingWorkspace => "missing-workspace",
        Basis::WideRuntime => "wide-runtime",
    }
}

fn read_receipt(
    fields: &mut std::str::Split<'_, char>,
    key: &RequestKey,
    latest_ms: u64,
) -> io::Result<Receipt> {
    let evaluated_at_ms = timestamp(fields)?;
    let decision = match fields.next() {
        Some("accept") => Decision::Accept,
        Some("decline") => Decision::Decline,
        Some("session") => Decision::AcceptForSession,
        _ => return Err(invalid()),
    };
    let basis = match (fields.next(), decision) {
        (Some("person"), _) => Basis::Person,
        (Some("allowed"), Decision::Accept) => Basis::CommandAllowed,
        (Some("denied"), Decision::Decline) => Basis::CommandDenied,
        (Some("missing-prompt"), Decision::Decline) => Basis::MissingPrompt,
        (Some("missing-workspace"), Decision::Decline) => Basis::MissingWorkspace,
        (Some("wide-runtime"), Decision::Decline) => Basis::WideRuntime,
        _ => return Err(invalid()),
    };
    let binding = read_binding(fields, key)?;
    if evaluated_at_ms > latest_ms || evaluated_at_ms >= binding.expires_at_ms {
        return Err(invalid());
    }
    let (actor, action) = if basis == Basis::Person {
        (Actor::Person, Action::Person(decision))
    } else {
        (Actor::Bridge, Action::Automatic)
    };
    Ok(Receipt {
        version: 2,
        evaluated_at_ms,
        actor,
        approver_session: None,
        action,
        binding: Some(binding),
        outcome: Outcome::Resolved { decision, basis },
    })
}
