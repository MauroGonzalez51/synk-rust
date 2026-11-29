# Rules

- No nested `if` expressions or `match` chains for flow. Small functions, early returns.
- No `unwrap()`/`expect()` outside tests. Propagate with `?`. Errors: `thiserror` (lib-style) or `anyhow` (bin).
- No lossy `as` casts. Use `From`/`TryFrom`. Evaluate `as` case by case.
- No `unsafe` unless user approves.
- `serde` for config: derive as-is, no explanations.
- cargo only for build/test/run. No moon.
- Review every change with user: copy file to temp dir (cp), user reviews by hand, then apply via patch. Never edit the temp copy and copy back yourself.
- After applying a patch: `cargo fmt` then `cargo clippy --fix --allow-dirty`.
- Caveman style for replies. Keep code and identifiers exact.
