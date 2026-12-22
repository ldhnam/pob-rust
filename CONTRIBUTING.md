# Contributing

pob-rust aims for the same numbers as [Path of Building](https://github.com/PathOfBuildingCommunity/PathOfBuilding)
(PoB). For anything bigger than a small fix, open an issue first, so we don't both write it.

## Setup

See [Getting started](README.md#getting-started) for the requirements. Then:

```sh
cargo install --locked cargo-nextest     # the test runner
cargo install --locked cargo-deny        # checks the dependencies
cargo xtask fetch-upstream               # a local clone of PoB (about 1.4 GB), for the dev tools
```

The tests replay stored results, so they run without the PoB clone. You need it to export data or
fixtures, to regenerate code, and to look up how PoB does something.

## Before you open a pull request

CI is switched off, so nothing checks a pull request for you. Run this, and say in the pull request
that it passes:

```sh
cargo xtask check --changed   # formatting, clippy, and the tests your changes can affect
cargo xtask check             # everything: all tests, wasm build, generated code
```

It needs the PoB clone, and the wasm target (`rustup target add wasm32-unknown-unknown`). The
[security checklist](docs/10-security.md#3-secure-development-checklist-per-pr) applies to each pull
request too.

## Rules

- **PoB's numbers win, oddities included.** Don't fix a PoB bug here. Copy it, add it to
  [docs/upstream-quirks.md](docs/upstream-quirks.md), and pin it with a test.
- **Check against PoB.** New calculations need a fixture exported from PoB, not expected values
  written by hand. See [docs/07-testing-and-parity.md](docs/07-testing-and-parity.md).
- **Don't edit `src/generated/` by hand.** Change the generator in `tools/pob-export` and rerun
  `codegen`.
- **Never commit** PoB's Lua source, or other people's builds or build codes. Test builds are made
  for this repo.
- **Comments are for a reader who is learning Rust.** Say "Path of Building" or "PoB" rather than
  "upstream", and explain why a behaviour copies PoB. Leave out task ids.
- **Keep `docs/` in sync** with the code.

[TASKS.md](TASKS.md) lists what is being worked on; each task says when it is done.

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/):

```
<type>(<scope>): <summary in the imperative, lower case, no final period>

<optional body: what changed and why, wrapped at 72 columns>
```

- **type:** `feat` (new behaviour), `fix` (bug fix), `docs`, `test`, `refactor` (no behaviour change),
  `perf`, `build` (Cargo, dependencies), `ci`, `chore` (setup, tooling, prototypes), `style`.
- **scope** (optional): the area changed, usually the crate without `pob-`: `gui`, `tree`, `build`,
  `import`, `items`, `skills`, `data`, `export`, `types`, `mods`, `modparser`, `lua-pattern`, `calc`,
  `parity`, `xtask`, `assets`.
- **summary:** at most 72 characters including the prefix, e.g.
  `feat(gui): lay out the Skills tab like SkillsTab.lua`.
- **no task ids:** don't put [TASKS.md](TASKS.md) ids (`T3.7`, `D1`) in the subject or body.
- **breaking changes:** add `!` after the type or scope (`feat(build)!: ...`) and explain in the body
  with a `BREAKING CHANGE:` footer.

## Security and license

Report security issues as [SECURITY.md](SECURITY.md) says, not in a public issue.

Contributions are under the project's [MIT license](LICENSE). If you bring in code or data from
elsewhere, add its notice to [THIRD_PARTY.md](THIRD_PARTY.md).
