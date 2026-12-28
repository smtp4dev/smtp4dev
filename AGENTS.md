# smtp4dev Maintenance Instructions

**Always follow these instructions first, then use repository docs and tests for details.**

## Branch and dual-implementation policy (mandatory)

- `V3` is the stable v3 **.NET** implementation and remains the stable line for now until we receive feedback on v4.
- `master` is the v4 **Rust** implementation.
- **For now, every feature and bug fix must consider both implementations.** Implement or mirror the change on both `V3` (.NET) and `master` (v4 Rust) unless the change is genuinely specific to one implementation. PRs must state which branches were updated and link the companion PR/commit when applicable.
- Do not merge a behaviour change without checking the impact on the other branch and running the relevant tests for both.
- `V3` should remain serviceable for existing stable users while `master` (v4 Rust) is validated; release cutover to v4 happens only after feedback.

## Repository layout

- `master` (this branch): Rust workspace (`crates/`), shared GPUI Fluent UI (native desktop + browser WASM), packaging scripts, parity tests and bundled WASI runtimes under `assets/`.
- `V3`: .NET 10 / Vue.js 3 implementation (`Rnwood.Smtp4dev/`, `smtpserver/`, `imapserver/`, etc.).

## Building and testing (v4 Rust / `master`)

- Requirements: Rust toolchain, Node.js 20+, GPUI WASM tooling for UI changes, and the pinned smtp4dev 3.21.0 reference for parity tests.
- Workspace check/tests: `cargo test --workspace --locked`
- Build browser UI WASM when `crates/smtp4dev-desktop` or `crates/smtp4dev-gpui-web` changes: `./scripts/build-gpui-wasm.ps1 -Profile release`
- Parity and browser E2E suites live in `tests/parity/` (see `tests/parity/README.md`). Keep the bundled `.NET 3.21.0` reference for meaningful parity checks.
- Release/packaging rules are in `RELEASING.md`; archive layout checks are in `scripts/smoke-test-archive.ps1`.

## Building and testing (v3 .NET / `V3`)

- Requirements: .NET 10 SDK, Node.js 20+ / npm 10+.
- Restore/build: `dotnet restore` and `dotnet build Rnwood.Smtp4dev/Rnwood.Smtp4dev.csproj`
- Tests: `dotnet test smtpserver/Rnwood.SmtpServer.Tests -c Release` and the other test projects on `V3` as appropriate.
- Frontend lint: `cd Rnwood.Smtp4dev/ClientApp && npm run lint`
- Validate SMTP, web UI, sessions and API flows manually or through the test suites before merging changes.

## Pull requests

- Use Conventional Commits titles: `type(optional-scope): lowercase description`.
- Describe user impact and list both branches covered. If a change cannot apply to one branch, explain why.
