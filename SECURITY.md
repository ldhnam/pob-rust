# Security Policy

## Reporting a vulnerability

Please **don't open a public issue** for security problems.

Report them privately through GitHub: open the repository's **Security** tab and choose
**Report a vulnerability** (GitHub private vulnerability reporting).

Please include:
- what is affected (crate, app version or commit, platform)
- steps or an input that reproduces it (e.g. a build code or item text)
- the impact you expect

We aim to acknowledge reports within 7 days and to agree on a disclosure date with you once a fix is
ready.

## Scope

In scope: the engine crates, the CLI and GUI apps, the auto-updater, and release artifacts.
Examples: crashes or hangs from crafted build codes or items, token leaks, update verification bypass.

Out of scope: vulnerabilities in upstream Path of Building itself (report them upstream), and the
game's own servers or APIs.

How the project handles security is described in [docs/10-security.md](docs/10-security.md).
