# 10 — Security

PoB-style apps look harmless (a calculator for a game), but they parse untrusted input all day: users
paste build codes and item text from strangers, open links from forums, and connect their game account.
This doc lists what we protect, where the risks are, and the rules each component must follow.

## 1. Assets to protect

| Asset | Why it matters |
|-------|----------------|
| User's machine | Builds and item text come from strangers. Parsing them must never run code, write files, or hang the app |
| PoE account access (OAuth tokens) | Grants access to the user's characters and stash. Theft = account privacy breach |
| User privacy | Build files contain account and character names. Usage must not leak to third parties |
| Release integrity | Users install our binaries and auto-updates. A compromised release or update channel hits everyone |
| Developer machines and CI | Dev tools run upstream Lua code and process public builds |

## 2. Threats and mitigations by area

### 2.1 Untrusted input parsing (engine crates, GUI)

Inputs: build share codes, build XML, item text (clipboard), passive tree URLs, character JSON from
the PoE API, build site responses, data files.

| Threat | Mitigation |
|--------|------------|
| **Decompression bomb**: a small build code inflates to gigabytes | Cap decompressed size (default 16 MB, far above real builds) and stream-decode with a limit. Same for any zip/zlib data |
| XML attacks (entity expansion, external entities, deep nesting) | `quick-xml` doesn't expand custom entities or fetch external ones. Reject DOCTYPE. Cap nesting depth and attribute/element counts |
| Pathological but valid builds (thousands of items/gems, huge trees, trigger loops) | Hard limits on collection sizes at load. Iteration caps in trigger/mirage resolution. Calc time budget in the GUI (cancel and report) |
| Panics on malformed input (index out of range, unwrap) | Parsers return `Result`, never panic on input. **Fuzz** every parser (`cargo-fuzz`): build code, XML, item text, tree URL, Lua patterns. Fuzzing runs in CI on a schedule |
| Path traversal from build content (e.g. a file name inside data) | Build content never names files we open. Build library paths are built from sanitized names inside the user's build folder only |
| Malicious text in tooltips (PoB color codes, control characters, huge strings) | Render as plain text after parsing color escapes. Strip control characters. Cap string lengths |

### 2.2 Network and account import (`pob-import`)

| Threat | Mitigation |
|--------|------------|
| OAuth token theft | OAuth 2 with PKCE (public client), minimal scopes, short-lived tokens. Store refresh tokens in the **OS keychain** (`keyring` crate), never in build files, settings files, or logs |
| Token or cookie leakage in logs and crash reports | Redact `Authorization` headers and token fields in `tracing` output. No request/response body logging by default |
| MITM | HTTPS only (`rustls`), certificate validation always on, no "ignore TLS errors" option |
| SSRF / unexpected hosts when importing from links | Allowlist of known build sites and API hosts. Users can't make the app fetch arbitrary URLs. Matters most if the engine is later run as a web service |
| Hostile responses from build sites | Treated exactly like pasted input (§2.1 limits apply). Response size cap and timeouts |
| API abuse / bans | Honor GGG rate-limit headers. Send a `User-Agent` as GGG's API policy requires. Never put the user's personal data in it without their consent |

### 2.3 Privacy

- **No telemetry** by default. Any future opt-in telemetry is documented and anonymous.
- Build files can contain account and character names (`<Import>`). Exports offer to strip them. The
  parity corpus is anonymized before commit (see `tests/corpus/README.md`).
- The web build fetches game data from its own origin only. No third-party CDNs or analytics.

### 2.4 Supply chain

| Control | Status |
|---------|--------|
| `cargo-deny`: advisories (RustSec), license allowlist, banned sources, no unknown registries or git deps | ✅ `deny.toml`, runs in CI |
| `Cargo.lock` committed (we ship binaries) | ✅ |
| Toolchain pinned (`rust-toolchain.toml`) | ✅ channel `stable`. Pin an exact version before the first release |
| Upstream PoB pinned by full commit SHA, and the fetch verifies HEAD equals the pin | ✅ `upstream.toml`, `cargo xtask fetch-upstream` |
| GitHub Actions pinned by commit SHA, `permissions: contents: read` by default | ⚠️ permissions done. Pin action SHAs before making the repo public |
| Dependabot / Renovate for Cargo and Actions | ⬜ when the repo goes on GitHub |
| New dependencies reviewed (maintenance, `unsafe` use, transitive weight) | Process: mention the reason in the PR |

### 2.5 `unsafe` code

- Workspace lint `unsafe_code = "deny"`. Engine crates have **zero** `unsafe`.
- Exceptions need `#[allow(unsafe_code)]` on the smallest scope with a `SAFETY:` comment explaining why.
  Current exceptions:
  - `tools/parity` (dev tool only): `Lua::unsafe_new_with` to load Lua's `debug` library for tracebacks.
- Any future `unsafe` in shipped crates (e.g. performance work) also needs a Miri test.

### 2.6 Dev tooling: running upstream Lua (`tools/parity`, `tools/pob-export`)

The oracle runs upstream PoB's Lua code inside an embedded LuaJIT with file access, and feeds it
public builds.

- Only code from the **pinned upstream commit** is executed. `require_checkout` refuses to run if the
  clone's HEAD isn't the pin.
- The VM removes `os.execute`, `io.popen`, `package.loadlib` and native module loading before any
  build is processed (upstream doesn't use them in headless mode). ✅ implemented in `driver.rs`.
- The oracle doesn't use the network (`lcurl` is stubbed out).
- In CI, the oracle runs in an unprivileged container job with a read-only checkout and no secrets.
- Exported data (`data/*.json`) is reviewed as a diff in PRs like code, since the app trusts it.

### 2.7 Releases and updates

| Threat | Mitigation |
|--------|------------|
| Tampered downloads | Release builds come only from CI (no local builds uploaded). Publish SHA-256 checksums. Sign artifacts (macOS: Developer ID + notarization; Windows: Authenticode) |
| Compromised update channel | Auto-update downloads are verified against an **ed25519 signature** (e.g. minisign) with the public key embedded in the app, before anything is replaced. HTTPS alone isn't enough. Updates never run scripts |
| Downgrade attacks | Updater refuses versions older than the installed one unless the user asks |
| Leaked signing keys | Keys live in CI secrets / hardware tokens, with a documented rotation procedure |

### 2.8 Web build (wasm)

- Strict Content-Security-Policy: no inline scripts, no `eval`, `connect-src` limited to our origin
  and the allowlisted APIs.
- Subresource Integrity on static assets. Builds live in the URL fragment or local storage, never sent
  to our server unless the user shares them.
- Account import isn't offered on web until there's a design for OAuth tokens in the browser.

## 3. Secure development checklist (per PR)

- [ ] New input parsing: has size/depth limits, returns errors instead of panicking, and has a fuzz target or a ticket for one.
- [ ] No secrets, tokens, or personal data in code, tests, fixtures, logs, or the corpus.
- [ ] No new `unsafe` without an `#[allow]` + `SAFETY:` comment, and an entry in §2.5.
- [ ] New dependency: justified in the PR, `cargo deny check` passes.
- [ ] Network code: host allowlist, timeouts, response size cap, TLS validation on.

## 4. Reporting vulnerabilities

See [SECURITY.md](../SECURITY.md). Use GitHub's private vulnerability reporting, not a public issue.

## 5. Security work in the roadmap

Tracked in [TASKS.md](../TASKS.md) next to the feature that introduces the risk:

| Task | Milestone |
|------|-----------|
| Fuzz target for `pob-lua-pattern` | M3 (T3.1) |
| Decompression cap + XML limits + fuzz targets for build code/XML/item text/tree URL | M4–M5 |
| Calc iteration caps and GUI time budget | M6–M7, M9 |
| OAuth with PKCE + OS keychain + log redaction | M10 (account import) |
| Pin Actions SHAs, Dependabot, exact toolchain pin | before going public |
| Signed releases + signed auto-updates | M11 |
