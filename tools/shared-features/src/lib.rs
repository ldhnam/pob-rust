//! An empty crate that makes every cargo command build the dependencies the same way.
//!
//! Cargo turns on the features that the chosen crates ask for. So `cargo test -p pob-calc` and
//! `cargo test --workspace` built, say, `serde` with different features: two copies of it, and of
//! each of our crates that use it. Switching between the two compiled everything again and filled
//! `target/`. The crates at the bottom depend on this one, which asks for all those features, so
//! there is one copy. (Cargo's own setting for this, `resolver.feature-unification`, isn't stable.)
//!
//! The test `every_crate_builds_the_same_dependencies` in `xtask` finds what is missing here.
