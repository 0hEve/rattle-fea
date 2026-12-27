# Rattle FEA development

Use small, tested changes. Keep user geometry, local paths and generated artifacts out of Git.
All geometry uses mm, loads use N, and stress and pressure use MPa. A positive pressure acts inward.
Node, element and face-array indices start at zero. Use face IDs to store selections.

The core owns the engineering model. The desktop, CLI and MCP must use its validated inputs
and the same solution. Keep solver arithmetic in the Rust-compatible subset of Rattle.
Check shared .rt files with Rattle as well as running the Rust tests. Avoid claims of formal proof
or measured performance unless there is reproducible evidence.

For desktop development use cargo run -p rattle-desktop. Run cargo fmt --all --check
and cargo test --workspace before integration. Focused changes can use cargo test -p <package>.
Avoid committing unrelated lockfile or formatter churn. Document external tools and versions.
