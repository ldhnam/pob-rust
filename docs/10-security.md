# 10 — Security

Path of Building (PoB) is the community build planner for Path of Exile, written in Lua. Apps like
it look harmless (a calculator for a game), but they parse untrusted input all day: users paste
build codes and item text from strangers, open links from forums, and connect their game account.
This doc lists what we protect, where the risks are, and the rules each part must follow.
Each measure is marked **built** or planned.

## 1. Assets to protect

| Asset | Why it matters |
|-------|----------------|
| User's machine | Builds and item text come from strangers. Parsing them must never run code, write files, or hang the app |
| PoE account access (OAuth tokens) | Grants access to the user's characters and stash. Theft = privacy breach |
| User privacy | Build files contain account and character names. Usage must not leak to third parties |
| Release integrity | Users install our binaries and updates. A compromised release or update channel hits everyone |
| Developer machines and CI | Dev tools run PoB's Lua code and process public builds |

## 2. Threats and mitigations by area

### 2.1 Untrusted input parsing (engine crates, GUI)

Inputs: build share codes, build XML, item text (clipboard), passive tree links, character JSON from
the PoE API, build site responses, data files.

| Threat | Mitigation | Status |
|--------|------------|--------|
| **Decompression bomb**: a small build code inflates to gigabytes | Decoding stops at 16 MB (`pob_build::code`, `MAX_XML_BYTES`), far above real builds | **Built** for share codes |
| Huge item text (clipboard, build files) | `pob_items::check_item_text`: at most 512 KB and 8,192 lines per item (the largest unique is 78 KB). Socket counts from mods are capped at 100 | **Built** (`parse_item_checked`, `load_item_checked`) |
| XML attacks (entity expansion, external entities, deep nesting) | `quick-xml` doesn't fetch external entities. We reject DOCTYPE, so no custom entities can be defined. Like PoB, we decode only the five standard entities and drop every other reference. Input capped at 16 MB, nesting at 64 levels, 200,000 elements, 64 attributes per element (`pob_build::xml`) | **Built** |
| Bad Lua patterns hanging the matcher | Step budget (10 million steps by default) and LuaJIT's recursion limit (`pob-lua-pattern`) | **Built** |
| Pathological but valid builds (thousands of items, trigger loops) | `pob_build::model::limits`, checked before loading: 256 specs, 5,000 items, 256 item/skill/config sets, 1,000 socket groups per set, 64 gems per group, 5,000 config values per set, 128-character gem names, item text within `check_item_text`. Gem name lookups (PoB's abbreviation patterns, built from the user's text) have a 20,000-step budget per gem. Finding an item line's scalable form (PoB tries every subset of the line's numbers) stops after 2,000 tries, which real lines never reach. Iteration caps for triggers/mirages and a calc time budget: planned (M6–M7) | **Built** for loading |
| Panics on malformed input | Parsers return `Result`. **Fuzz** every parser with `cargo-fuzz` | **Built** for Lua patterns (`fuzz/fuzz_targets/lua_pattern.rs`, plus a stable test with 20,000 random inputs) and item text (`fuzz/fuzz_targets/item_text.rs`, plus `item_text_safety`: 1,000 mutated uniques and fragments parsed, built and written back). Build files (`build_xml`: load, save, load again), share codes (`share_code`, including the 16 MB cap) and tree links (`tree_link`, every tree version), plus `build_safety`: 400 mutated builds loaded and saved, and the limits. Scheduled fuzzing: planned |
| Path traversal from build content | Build content never names files we open. The GUI opens and saves only the path the user types. A future build library builds paths from cleaned names inside the build folder | **Built** (no file names from content). Build library: planned |
| Malicious text in tooltips (colour codes, control characters, huge strings) | PoB colour codes are parsed into styled text, never interpreted otherwise | **Built**. Stripping control characters and capping string lengths: planned |

### 2.2 Network and account import (`pob-import`)

**Built** (build site links, desktop only, `crates/pob-import/src/lib.rs`):
- Host allowlist: only `pobb.in` and `poe.ninja`. Users can't make the app fetch arbitrary URLs.
- HTTPS only. TLS through `ureq`'s default `rustls`, with certificate checks always on and Mozilla's
  root certificates bundled (`webpki-roots`). No "ignore TLS errors" option.
- Redirects are followed by hand (at most 3), and every hop is checked against the allowlist.
- 20 s timeout, 4 MB response cap. The response must look like a build code, and is then treated
  like pasted input (§2.1 limits apply).
- Generic User-Agent `pob-rust/<version>` with no personal data.

**Built** (timeless jewel tables, desktop only, `download_table_file`): the first time a build has
a Glorious Vanity or an abyss jewel, the app downloads that jewel's table (22 to 30 MB) without
asking, and shows a warning line meanwhile.
- One host, `raw.githubusercontent.com`, and only PoB's repository at the commit our data comes
  from. Build links can't reach this host.
- The size and SHA-256 of every file are in `data/poe1/timeless.json`; anything else is refused.
  The size also caps the response, with a 120 s timeout per file.
- The request says nothing about the build beyond which table is needed. Files are kept in the
  app's cache folder.

**Built** (characters of public profiles, desktop only, `crates/pob-import/src/account.rs`): only
when the user types an account name and presses Start or an import button.
- One host, `www.pathofexile.com`, with the rules above (HTTPS, redirects by hand, 20 s, 4 MB, the
  same User-Agent). Build links can't reach it. No sign-in and no cookies are sent.
- The site's rate-limit headers (`X-Rate-Limit-*`, `Retry-After`) are followed: a wait of up to 10 s
  is done, for a longer one the user gets a message and nothing is sent.
- The account name goes into the request and nowhere else: not into the build, a file or an error.
  The character's name becomes the name of an unsaved build in the top bar.
- The answers are untrusted input: what doesn't fit is skipped, and the build limits hold
  (`odd_characters_are_harmless`, `odd_trees_are_harmless`).

**Built** (the trade site's leagues, desktop only, `crates/pob-import/src/trade.rs`): one request
when "Buy Similar" opens for the first time.
- One fixed address on `www.pathofexile.com`, with the rules above and a 256 KB cap. It says nothing
  about the build or the item. If the site refuses, the four permanent leagues are offered.
- The search itself isn't sent by the app. "Open URL" gives the user's browser a link that holds the
  ticked stats, only on that click (or Enter). The host is fixed; league and search are
  percent-encoded.

**Planned** (import with a sign-in, M10):

| Threat | Mitigation |
|--------|------------|
| OAuth token theft | OAuth 2 with PKCE (public client), minimal scopes, short-lived tokens. Refresh tokens in the **OS keychain** (`keyring` crate), never in build files, settings or logs |
| Tokens leaking into logs and crash reports | Redact `Authorization` headers and token fields in logs. No request/response body logging by default |
| API abuse / bans | Honour GGG's rate-limit headers (built, see above). Send the `User-Agent` GGG's API policy requires, without the user's personal data unless they agree |

### 2.3 Privacy

- **No telemetry. Built:** the app sends nothing anywhere except the build site downloads and
  characters the user asks for, and the timeless jewel tables a build needs (§2.2). Any future opt-in telemetry must be documented and anonymous.
- Build files can contain account and character names (`<Import>`). Planned: exports offer to
  strip them. The corpus is anonymized before commit (see `tests/corpus/README.md`).
- **Built:** the web build fetches game data and art from its own origin only. No third-party CDNs
  or analytics.

### 2.4 Supply chain

| Control | Status |
|---------|--------|
| `cargo-deny`: advisories (RustSec), license allowlist, no unknown registries or git dependencies | ✅ `cargo xtask check` runs it. `deny.toml` gives the reason for each exception |
| `Cargo.lock` committed (we ship binaries) | ✅ |
| Toolchain pinned (`rust-toolchain.toml`) | ⚠️ channel `stable` only. Pin an exact version before the first release |
| PoB pinned by full commit SHA; tools check the checkout matches | ✅ `upstream.toml`. `cargo xtask fetch-upstream` checks out the pin and verifies HEAD; the tools refuse to run on another commit |
| GitHub Actions pinned by commit SHA, `permissions: contents: read` by default | ⚠️ permissions done. Actions use version tags (`@v4`); pin SHAs before going public |
| CI running these checks | ⚠️ `.github/workflows/ci.yml` exists, but the workflow is disabled on GitHub for now |
| Dependabot / Renovate for Cargo and Actions | ⬜ planned (before going public) |
| New dependencies reviewed (maintenance, `unsafe` use, size) | Process: give the reason in the PR |

### 2.5 `unsafe` code

- Workspace lint `unsafe_code = "deny"`. **Built:** the engine and app crates have no `unsafe`.
- Exceptions need `#[allow(unsafe_code)]` on the smallest scope with a comment explaining why.
  Current exceptions:
  - `tools/pob-lua-host` (dev tool, used by `parity` and `pob-export`): `Lua::unsafe_new_with` to
    load Lua's `debug` library for tracebacks and the transpiler's source lookups.
- Any future `unsafe` in shipped crates also needs a Miri test.

### 2.6 Dev tools that run PoB's Lua (`tools/parity`, `tools/pob-export`)

These tools run PoB's Lua code inside an embedded LuaJIT with file access, and feed it builds.

- **Built:** only code from the **pinned PoB commit** runs. `require_checkout` refuses to run if
  the clone's HEAD isn't the pin.
- **Built:** before any build is processed, the VM removes `os.execute`, `io.popen`,
  `package.loadlib` and the native module search path (PoB doesn't use them headless). See
  `tools/pob-lua-host/src/driver.rs`.
- **Built:** no network. `lcurl` is replaced by a stub.
- Planned: run the oracle in CI in an unprivileged container with a read-only checkout and no
  secrets. Today it only runs locally.
- Exported data (`data/*.json`) and generated code are reviewed as diffs like code, since the app
  trusts them.

### 2.7 Releases and updates — planned (M11)

| Threat | Mitigation |
|--------|------------|
| Tampered downloads | Release builds only from CI. Publish SHA-256 checksums. Sign artifacts (macOS: Developer ID + notarization; Windows: Authenticode) |
| Compromised update channel | Updates are verified against an **ed25519 signature** (e.g. minisign) with the public key built into the app, before anything is replaced. HTTPS alone isn't enough. Updates never run scripts |
| Downgrade attacks | The updater refuses older versions unless the user asks |
| Leaked signing keys | Keys live in CI secrets or hardware tokens, with a written rotation procedure |

### 2.8 Web build (wasm)

- **Built:** account import and build link import are not offered on the web.
- Planned: a strict Content-Security-Policy (no inline scripts, no `eval`, `connect-src` limited to
  our origin and allowlisted APIs). Today `index.html` (written by `cargo xtask web`) has no CSP
  and loads the app with a small inline module script.
- Planned: Subresource Integrity on static assets. Builds kept in the URL fragment or local
  storage, never sent to a server unless the user shares them.

## 3. Secure development checklist (per PR)

- [ ] New input parsing: has size/depth limits, returns errors instead of panicking, and has a fuzz target or a task for one.
- [ ] No secrets, tokens, or personal data in code, tests, fixtures, logs, or the corpus.
- [ ] No new `unsafe` without an `#[allow]` + comment, and an entry in §2.5.
- [ ] New dependency: justified in the PR, `cargo deny check` passes.
- [ ] Network code: host allowlist, timeouts, response size cap, TLS checks on.

## 4. Reporting vulnerabilities

See [SECURITY.md](../SECURITY.md). Use GitHub's private vulnerability reporting, not a public issue.

## 5. Security work in the roadmap

Progress is tracked in [TASKS.md](../TASKS.md), next to the feature that brings the risk:

| Work | Milestone | Status |
|------|-----------|--------|
| Fuzz target and step budget for `pob-lua-pattern` | M3 | **Done** |
| Share code decompression cap, XML DOCTYPE/depth/size limits, build site network rules | M9 | **Done** |
| Fix the `cargo deny` license failures | — | Done |
| XML count caps, fuzz targets for build code, XML, item text, tree links | M4–M5 | Planned |
| Calc iteration caps and GUI time budget | M6–M7 | Planned |
| OAuth with PKCE, OS keychain, log redaction | M10 (account import) | Planned |
| Pin Actions SHAs, Dependabot, private vulnerability reporting, exact toolchain pin | before going public | Planned |
| Signed releases and signed updates | M11 | Planned |
