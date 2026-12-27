# Run Rattle on Apple Silicon

Use an Apple Silicon Mac running macOS 13 or later with Xcode Command Line
Tools. Run these commands from the repository root.

```sh
tools/rattle/rattle-mac --setup
tools/rattle/rattle-mac tools/rattle/example/main.rt
```

The second command compiles a native arm64 executable, runs it and returns its
exit status. Expect `residual norm = 5`. Setup is optional. The first build
fetches missing assets automatically. To keep the executable for later,
provide an output path with `-o`.

```sh
mkdir -p target
tools/rattle/rattle-mac tools/rattle/example/main.rt -o target/residual
./target/residual
```

## Check both compilers

Run `tools/rattle/test` with a local Rust compiler. The script looks for
`$RUSTC`, then `rustc` on PATH, then an installed stable toolchain via
`rustup`. Only this comparison needs Rust.

Both entry points use [the same numerical source](../tools/rattle/example/residual.rt)
directly. The example computes the residual `b - A x` for a diagonal matrix,
checks the three components `[3, -4, 0]` and checks their Euclidean norm.
The script also compares each program's output to the expected line.

| Entry point | How it loads a sibling module |
| --- | --- |
| [Rattle](../tools/rattle/example/main.rt) | `mod residual;` looks for `residual.rt`. The entry point returns a `u8` exit code. |
| [Rust](../tools/rattle/example/main.rs) | `#[path = "residual.rt"] mod residual;` gives Rust the explicit extension. |

Use the same pattern for a crate with multiple modules. Pass its `main.rt`
to `tools/rattle/rattle-mac`. Keep `#[path]` in the Rust host. This Rattle
release rejects it in `.rt` files. For nested modules, `mod inner;` inside
`kernel.rt` reads `kernel/inner.rt`. The example exercises `f64`, arrays,
slices, `Vec`, indexing, loops and `sqrt`. One further difference matters
for owned data. Rattle requires a value that goes out of scope to support
`Drop`. For a custom structure containing a vector, unpack its fields with
`let Output { values, count } = compute();` or return a tuple. The Rattle
`Drop` derive is unavailable in Rust.

## What runs locally

The [wrapper](../tools/rattle/rattle-mac) uses the independent
[Rattle MPE 2026.12.23.3 prerelease](https://github.com/punnerud/rattle-mpe/releases/tag/rattle-native-aarch64-macos-2026-12-23c)
and pins the two SHA-256 digests from its
[Homebrew formula](https://github.com/punnerud/homebrew-rattle/blob/f5bf69fe45f0d1a4f159bf7c357ea35df8c55e20/Formula/rattle-macos.rb).
It downloads about 125 MB into
`~/Library/Caches/rattle-fea/toolchains/rattle-native-aarch64-macos-2026-12-23c/`.
It leaves Homebrew, PATH and shell configuration unchanged.

Every invocation checks both the compiler and the library archive before
use. The compiler also has an ad hoc macOS signature, which checks file
integrity without authenticating a publisher. Builds extract the checked
library into a fresh private directory and clean it up on exit. Subsequent
builds work offline. For a checksum failure, remove the indicated cache file
and rerun setup. To uninstall, remove this release's cache directory.

**Use trusted source only.** The wrapper runs `rattle object --baseline`
and `rattle link --unproved`. This smoke test checks one numerical example.
It provides no formal proof or validation of a finite element solver.
