# Rails Gate

`rails-gate` is a standalone Rust workspace for Claude Code, Codex, and Gemini CLI hooks. It contains the Lane Permits decision library below; the hook binary remains a fail-closed scaffold. Its six floors are:

1. Secrets: never print or write a secret.
2. Real people: require explicit approval for the exact message.
3. Accounts: require approval to use the owner's accounts or sessions.
4. Spend: never exceed the stated cap.
5. Destructive data: require a recorded approval for irreversible deletes.
6. Git: prohibit bypassing hooks, force pushes, and `gh` writes.

Run `cargo build --locked` and `cargo test --locked`. The gate does not implement chat or Kit. Rails owns the MIT protocol and Kit v2 contracts, the FSL Workspace owns the chat host and rendering, and `rails-inbox` owns `NeedItem`, settling, and receipts.

## Lane Permits

`rails_gate::lane_permits` evaluates approval-only list, read, and decide operations. It authorizes the exact pending request before an explicit person decision or a delegated bridge decision. A bridge can only ask the gate to apply policy; it cannot choose a decision or supply the command. No handling of questions, parsing of MCP messages, or provider dispatch lives here.

- **Identity:** Build the caller from the authenticated server invocation, never from a sender/approver header or request body. Build live lane and request state from the current binding and provider projection, never from the attempted scope. Gate matches tenant, person, lane, agent, environment, project, thread and run, and the request key and revision. Home, office, inactive lanes, linked/read-only/thread-bound person clients, and agents cannot use this path. The person feature flag gates both paths; the bridge additionally requires its own verified enrollment. Person writes respect runtime and interaction ceilings.
- **Decisions:** Only a pending, respondable provider approval can resolve. Person clients choose `accept`, `decline`, or `acceptForSession` if offered. Automatic decisions are one-shot accept or decline; unavailable command policy leaves the request pending. Wide runtime modes and missing prompt/workspace fail closed. A trusted `CommandPolicy` must apply the shared classifier to the stored prompt and the live workspace values in the executor's filesystem. The gate does not reimplement shell parsing or worktree checks.
- **Lifecycle:** Expiry is exclusive. The durable ledger rejects clock rollback and records the clock high-water mark, pending bindings, closed keys, and successful decisions. Expired pending and closed records shrink to key-only tombstones; consumed keys and their original receipts are retained even after expiry. Request keys must never be reused. Durable v2 receipts record time, actor class, action, verified request binding, and outcome without copying prompts, provider reasons, or session identifiers. A receipt signifies a gate decision, not provider delivery.
- **Store:** On Linux with Rust 1.89 or newer, use `PermitLedger::create_durable` only for provisioning a new directory and `PermitLedger::open_durable` thereafter. Put it on a trusted, private local filesystem with directory locks and fsync support. Never create a replacement when open fails or restore an older snapshot: keep the path and state across restarts. The store permits one open ledger at a time, uses a checksummed atomic snapshot, and rejects invalid state or failed writes. After a write failure, stop dispatch and reopen; a commit may have reached disk even if the caller did not receive success. The 16 MiB snapshot limit fails closed; retention/export or a higher-capacity backend is required before reaching it. `resolution_receipt` is an internal audit lookup, not a caller-authorized endpoint. `PermitLedger::default()` remains in-memory only.
- **Cutover boundary:** Use the existing T3 contracts for authorization projection, runtime requests, offered decisions and dispatch, not a second wire schema. Re-register pending requests from the current trusted provider projection after restart; their prompt and offered choices are not restored from storage. At live cutover the host must supply a trusted clock and invocation provenance, hold live authorization and consume under the same transaction or lock, and durably deduplicate provider dispatch. UI hold/retry, steer/queue fallback, note throttling, and provider dispatch/sequence receipts remain integration work; do not treat a gate receipt as provider delivery or removal of the fork dependency.

Reference owners: `shelf-group/rails-one` at `c7a04b6a10a57c3bea4839bd4258486e9b908be8`, `runner/chat-bridge-lane-permits.mjs` and `runner/chat-bridge-permit-rule.mjs`; the T3 fork at `19326d148e1`, `apps/server/src/mcp/toolkits/thread/pendingRequests.ts`, `apps/server/src/mcp/McpToolAccess.ts`, and `apps/server/src/mcp/threadAccess.ts`. To run the optional cross-repo proof against a local Rails One checkout, set `RAILS_LANE_PERMIT_RULE` to the absolute path to the classifier and run `cargo test --locked --test lane_permit_reference -- --ignored` on Linux with Git and Node installed.

## Repository Map

Keep all five target repositories private during setup. Owners below are functional owners, not GitHub team assignments.

| Repo | Tier | License | Owner |
| --- | --- | --- | --- |
| `shelf-group/rails` | 1: self-hostable | FSL-1.1-MIT; contracts and specs MIT | Rails modular arch |
| `shelf-group/rails-cloud` | 2: managed hosting | Proprietary | Rails Cloud |
| `shelf-group/botplace` | 3: marketplace | Proprietary | Botplace |
| `shelf-group/rails-gate` | Companion: local hook binary | MIT | Rails Gate |
| `shelf-group/rails-ios` | Companion: native client | Proprietary | Rails iOS |

`shelf-group/rails-one` remains the pre-GA source of truth and is unchanged.
