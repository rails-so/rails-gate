# Rails Gate

`rails-gate` is a standalone Rust binary for Claude Code, Codex, and Gemini CLI hooks. This Cargo workspace is a placeholder; it does not enforce policy yet. Its six floors are:

1. Secrets: never print or write a secret.
2. Real people: require explicit approval for the exact message.
3. Accounts: require approval to use the owner's accounts or sessions.
4. Spend: never exceed the stated cap.
5. Destructive data: require a recorded approval for irreversible deletes.
6. Git: prohibit bypassing hooks, force pushes, and `gh` writes.

Run `cargo build --locked` and `cargo test --locked`. The gate does not implement chat or Kit. Rails owns the MIT protocol and Kit v2 contracts, the FSL Workspace owns the chat host and rendering, and `rails-inbox` owns `NeedItem`, settling, and receipts.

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
