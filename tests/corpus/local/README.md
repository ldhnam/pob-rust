# Local builds

Builds you paste from build sites for testing on your machine. Everything here except this README is
gitignored, because these are other players' characters.

1. Paste PoB build codes into `builds.txt`, one per line, optionally labelled: `Witch: eNrtfW...`.
   Copy them in your browser ("Copy PoB code" on poe.ninja, "Export to PoB" on mobalytics, ...).
2. `cargo run -p pob-build --example local_corpus` decodes every code, writes it as
   `NN-<label>.xml`, checks it loads (tree, masteries, node mods) and lists which classes are covered.
3. `cargo run -p parity -- oracle tests/corpus/local` computes Path of Building's own numbers for them.

Build sites aren't fetched automatically: poe.ninja and mobalytics don't allow automated access.
