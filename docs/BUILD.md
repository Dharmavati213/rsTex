# Building and Releasing rstex

## Requirements

- Stable Rust 1.89 or newer (`File::try_lock`)
- `rustup component add llvm-tools` (for PGO builds; `llvm-profdata` must match rustc's LLVM version)
- At run time: a TeX Live or MiKTeX data tree (no external TeX binaries are used to compile)

## Standard release builds

```sh
cargo build --release -p rstex -p commute-cli
```

Produces `target/release/rstex` and `target/release/commute`.

`Cargo.toml` configures `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, and `debug = "line-tables-only"`. `.cargo/config.toml` enables:

- Linux (`x86_64-unknown-linux-gnu`): `+crt-static`, `-Crelocation-model=static` (non-PIE, avoiding startup relocations), and `--wrap`/`--defsym` to skip `crtbeginT.o`'s startup `.eh_frame` walk while preserving `.eh_frame_hdr` unwinding.
- Windows (`x86_64-pc-windows-msvc`): `+crt-static`.
- macOS: dynamic CRT (static CRT is not supported on macOS).

For bounds-checked debugging/testing of engine array accesses:

```sh
cargo test --workspace --features rstex-engine/checked
```

## PGO release builds

Profile-guided optimization is automated by `tools/pgo.py`, which instruments the binary, trains on public documents (format builds, ladder documents, warm/restored runs, and both native-diagram and real-PGF paths), merges profiles with equal per-document weighting, and compiles with `-enable-ext-tsp-block-placement`:

```sh
python3 -I tools/pgo.py --train public
```

The final binary is written to `<target>/pgo-build/final/rstex`. Pass `--no-bench` to skip the post-build summary table.

### Release checklist

1. Ensure TeX Live (`pdflatex`) is available if building oracle caches for training documents, and fetch public corpus sources (`tests/corpus/public/fetch.py`) if desired (without them, `tools/pgo.py` trains on the ladder and format builds).
2. Run `python3 -I tools/pgo.py --train public` on the tagged commit (PGO profiles must match the exact source code).
3. Verify the PGO binary against the test gates:
   ```sh
   tests/gate.sh release --engine target/pgo-build/final/rstex --only integration --only compare --only trip
   tests/gate.sh release --engine target/pgo-build/final/rstex --only native
   ```
   Also run the snapshot, page-record, and `--until-stable` checks (`tests/corpus/snapshot/run_snapshot.py`, `policy.py`, `warm_equals_cold.py`, `pages.py gate`, `tests/until_stable/run.py`) against the PGO binary, or run a full `tests/gate.sh ID`.
4. Strip the shipped binary (`strip -o rstex target/pgo-build/final/rstex`) while keeping the unstripped copy for symbolization.

Note: `-enable-ext-tsp-block-placement` is an internal LLVM flag; if a future rustc rejects it, it can be removed from `tools/pgo.py` at a minor performance cost. `tools/pgo.py` is tested on Linux; macOS and Windows releases ship without a profile.

## Updating TeX Live profiles

The native `tikz-cd` and `\pickup@font` fast paths verify macro hashes from `crates/engine/src/native_table.rs` and `crates/engine/src/native_font_table.in` against the installed TeX tree. On an unrecognized TeX Live update, rstex falls back transparently to real TeX macros (identical output, slower diagrams).

To check whether the current TeX tree is armed:

```sh
rstex --check-tree
```

To generate and verify a profile for a new TeX Live tree (with its `pdflatex` and `kpsewhich` first on `PATH`):

```sh
python3 -I tests/cd/native/new_profile.py -j 6
```

This builds a probe binary, generates the new profile alongside existing profiles (up to 16 supported), and verifies it against the tree's `pdflatex` across public diagrams, unit/adversarial suites, warm/cold equivalence, and the font fast path. On `VERDICT pass`, commit the updated table files. Use `tests/cd/native/gen_table.py --list` or `--drop ID` to inspect or remove old profiles.

## Cross-platform CI

`.github/workflows/ci.yml` verifies:

- Cross-compilation checks (`cargo check --workspace --target ...`) for `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, and `x86_64-pc-windows-msvc`
- `cargo test --workspace` on Linux, macOS, and Windows
- Integration and public corpus suites on Linux (including an optional official TeX Live oracle check via `RSTEX_ORACLE_DIR`) and `tools/ci/check_tree.py`
- Cross-OS determinism via `tests/cross_os/run.py`, verifying identical PDF and SVG SHA-256 hashes across Linux, macOS, and Windows for both cold and checkpoint-restored runs

### Platform notes

- **Line endings:** `.gitattributes` preserves LF bytes in test fixtures and oracle tables on Windows. Engine output is `\n` on all platforms.
- **macOS:** On Apple Silicon (16 KiB pages), format/checkpoint sections align to `FMT_ALIGN = 16 KiB` for private mappings. When copying a signed arm64 binary over an already-executed file, remove the destination first (`rm` before `cp`) so the kernel does not keep the old code signature cached.
- **Windows:** Engine POD memory is reserved with `VirtualAlloc(MEM_RESERVE)` and committed on demand via a vectored exception handler; `commit_range` runs before `ReadFile`/`WriteFile`. `--until-stable` spawns each subsequent pass as a child process rather than `exec`.
