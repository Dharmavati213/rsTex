# rstex Architecture

`rstex` is a TeX-to-PDF compiler written in Rust, porting pdfTeX (TeX Live 2026) with a focus on compilation speed while preserving compatibility with existing LaTeX documents. `commute` is a `tikz-cd`-compatible commutative diagram library and CLI sharing the same engine.

Both binaries are pure Rust with no C/C++ build dependencies beyond the system C runtime. At run time, `rstex` reads TeX Live or MiKTeX data files (packages, fonts, metrics) without invoking external TeX binaries. LuaTeX features (Lua, OpenType, `fontspec`, `unicode-math`) are out of scope. Legacy encTeX, MLTeX, IPC, src-specials, TCX tables (other than the built-in `cp227` printable table), and `mktex*` generators other than `mktexpk` are omitted.

## Repository layout

| Path | Description |
|---|---|
| `crates/engine` | Core pdfTeX engine port (`rstex-engine`), kept as a single crate because TeX's call graph is strongly connected |
| `crates/kpse` | kpathsea subset (`texmf.cnf`, `ls-R`, search paths, binary path index, directory listing cache) |
| `crates/fontfile` | Stateless Type 1 parser/subsetter, outline extractor, ENC/MAP parsers, ToUnicode generator |
| `crates/pdfio` | Pure-Rust deflate (`zlib-rs`) with worker pool, chunked PDF writer, MD5 |
| `crates/image` | JPEG, PNG, JBIG2, and PDF-inclusion readers |
| `crates/commute` | Standalone `tikz-cd` diagram geometry and PDF/SVG emitter (no engine dependency) |
| `crates/rstex` | `rstex` CLI and driver library: pdflatex-compatible flags, format auto-build, checkpoints, `--until-stable`, `--check-tree` |
| `crates/commute-cli` | `commute` CLI built on `crates/engine/src/session.rs` |
| `tools/` | WEB section lookup/generation scripts, coverage, PGO builder, profilers |
| `tests/` | TRIP/e-TRIP, unit/integration suites, ladder, corpus harness, SyncTeX, `commute` tests |
| `bench/` | Micro-benchmarks |

## Engine state and memory layout

The semantic core (scanner, expansion, `eqtb`, save stack, nodes, line breaking, page builder, math, alignments, e-TeX, pdfTeX extensions) follows pdfTeX's merged WEB semantics while using a compact, snapshot-friendly memory layout.

- **POD image (`Tex`) plus `Host`:** All persistent engine state lives in a single `#[repr(C)] struct Tex` containing scalars and inline fixed-capacity arrays, allocated in one lazily committed 2 MiB-aligned virtual reservation and never moved. Non-POD runtime state (open files, `World`, worker pools, static help strings) lives in `Tex.host` and is never snapshotted.
- **No raw pointers in POD:** All internal references are `u32` indices (`Ptr = u32`, `NULL = 0`, `mem_bot = 0`). Former C static tables (map tree, ToUnicode table, colorstacks, image table) are indexed arenas inside the POD image.
- **8-byte `Word`:** Halves `mem` footprint compared to 16-byte words. Fields cover `{ rh: u32, lh: u32 }`, `{ rh: u32, b0: u16, b1: u16 }`, `i32`, `f64` (glue ratio), and `4 x u16` (`qqqq`). Quarterwords are `u16`; engine integers are `i32` (with 64-bit intermediates where pdfTeX uses 64-bit `integer`).
- **`eqtb`, hash table, and string pool:** `eqtb` entries are 8 bytes; runtime control sequences are allocated sequentially above `eqtb_size` and initialized on demand. The hash table uses open addressing with `(hash32 << 32) | p` entries and parallel `text[p]`. WEB string literals are byte slices (`&'static [u8]`) with no `.pool` file.
- **Bounds checking:** Array access goes through `raw.rs`. It is unchecked in release builds and checked under `--features checked`. All other engine modules use `#![forbid(unsafe_code)]`.

## Token heap

Token lists are stored outside `mem` in a contiguous `u32` array `toks`:

- **Representation:** Each token is a `u32` (`cmd * 256 + chr` or `CS_TOKEN_FLAG + cs`). `0` never occurs as a token and terminates every list.
- **Blocks:** `[hdr][t0]...[tn][0]` where `hdr = (rc << 8) | size_class` and `rc` is the reference count minus one. `TokPtr = u32` points to the header (`0` is the empty list).
- **Allocator:** Exact size classes up to 64 tokens, geometric classes above, with per-class free lists and a bump frontier. When bump space is exhausted, larger free blocks are split or adjacent free blocks coalesced without moving live blocks.
- **Builders:** LIFO stacks `tb` (and `tx` for `\csname`/`\ifcsname`/`scan_keyword`) replace `temp_head`/`def_ref`/`backup_head` linked-list construction. `runaway()` reads the in-flight list directly from the builder mark.
- **Memory limit emulation:** `webmem.rs` tracks the equivalent WEB `dyn_used` limit so pathological infinite-loop documents hit the same main-memory capacity stop as pdfTeX without adding overhead to normal allocations.

## Host, World, and determinism

All OS interactions pass through `Host` and `World` (`lookup`, `read`, `stat`, `clock`, `env`, `shell`, `terminal`) with no direct syscalls elsewhere in the engine:

- Input files are read into memory (not `mmap`ed, avoiding file locks on Windows).
- Output streams (log, `.fls`, `\openout`, SyncTeX) are journaled so restored runs can materialize bytes identically.
- PDF output uses a chunk list with deferred offsets and no seek-back, preserving pdfTeX object numbering.
- `SOURCE_DATE_EPOCH` and `FORCE_SOURCE_DATE` are honored for reproducible runs.

## Formats, checkpoints, page records, and `--until-stable`

- **Flat format images (`image.rs`):** Formats are uncompressed flat images keyed on build ID and target, loaded by `image_load_bytes`. Read-mostly sections (`font_info`, trie, `str_pool`, `str_start`, `hash`, `arena`) are mapped privately on Unix (page-aligned at 16 KiB); write-heavy sections (`toks`, `eqtb`, `hash_tab`) are read into memory. Formats are auto-built on demand in the cache directory (`crates/rstex/src/autofmt.rs`) without `TEXMFHOME`.
- **Preamble checkpoints (`checkpoint.rs`):** Captured once `\document` reaches `\@input` (or `\document` if `\@input` is absent) at `main_control`'s main dispatch with `expand_depth_count == 0` and normal scanner status. Triggering uses a `CK_ARMED` bit on `eq_type`, costing nothing on the normal token loop.
  - **Validation:** Every external observation during the preamble (config, env, `ls-R` stats, `lookup` results including misses, file content/prefix hashes, stat-like primitives, and volatile clock/seed reads) is logged. A checkpoint is restored only if every observation replays identically.
  - **Whitelisted clock sequences:** Known preamble sequences in `expl3` (`\c_sys_*`) and `pgfmath` (`\pgfmath@rnd@z`) are armed on creation and patched on restore; any other volatile read, `\write18`, pipe, terminal read, error, or early shipout taints the run and disables checkpointing.
  - **Integrity & cache policy:** Files live under the user cache directory (created mode `0700`, opened with `O_NOFOLLOW`/`O_NONBLOCK`, published atomically via temp file + rename). Checkpoints are checksummed with XXH64 (metadata) and four-lane Fletcher (image), with a stat-keyed seal on Unix. Checkpoints are written immediately for preambles reading >= 200 KB and on the second identical run otherwise. Cache size is bounded (1 GiB / 30-day LRU for checkpoints).
- **Page records & rejoin (`checkpoint/pages/`):** Restored runs periodically record dirty 4 KiB image pages and observation deltas at page boundaries (`HASH.pg`), allowing subsequent edits later in a document to resume from the latest valid page record and rejoin unchanged tails once state converges. Controlled by `RSTEX_NO_PAGES`, `RSTEX_PAGE_CK`, and `--no-snapshot`.
- **Multi-pass driver (`crates/rstex/src/stable.rs`):** `--until-stable` runs passes (via `exec` on Unix, child wait on Windows) until read side files stop changing (up to `--max-passes`, default 5), matching `latexmk` convergence and error-recovery semantics, reporting stale `bibtex`/`biber`/`makeindex` dependencies via stderr and exit code `10`, preserving crash-safe side-file state in `<job>.rstex-state`, and short-circuiting unchanged no-op rebuilds (`RSTEX_NO_SHORTCUT` disables).

## Hot paths

- **Three-layer `get_next`:** `get_next_leaf` (`#[inline(always)]`) handles ordinary characters, braces, and non-outer control sequences from token lists; `get_next_hot` handles list end, common expansions, and file letters; `get_next_literal` implements the full WEB fallback.
- **Capture loops (`capture.rs`):** Tight loops over `toks` replace per-token `get_next` calls for macro argument scanning, group contribution, `scan_general_text`, and `pass_text`, bailing to the literal path on list end, `&`, out-param, non-long `\par`, `\noexpand`, `\endwrite`, or user `\outer` (`any_user_outer`). Undelimited pass-through arguments (`{#n}`) share existing blocks via reference counting when safe (`RSTEX_NO_SHARE` disables).
- **Expansion memoization (`case_memo.rs`) & `\pickup@font` fast path (`native_font.rs`):** Memoizes pure macro expansions and executes microtype's font-setup macro cluster directly when macro hashes match (`RSTEX_NO_PF` disables).
- **String search index:** `search_string` indexes format strings and runtime strings separately to avoid linear scans.
- **Stack & startup:** Runs the engine on a 1 GiB reserved stack (`swapcontext` on glibc Linux, dedicated thread elsewhere) and uses a minimal `no_main` entry point.

## PDF backend, fonts, output cache, and SyncTeX

- **Deflate & worker pool (`crates/pdfio`):** Uses pure-Rust `zlib-rs` (level 6 for content/object streams, level 1 for Type 1 font programs). Streams are always deflated whole for byte determinism. Worker threads start lazily once 128 KiB has been compressed (`RSTEX_DEFLATE_WORKERS` overrides); the main thread assigns object numbers and settles buffers before writing the xref table.
- **Fonts (`crates/fontfile`, `pdffont.rs`):** Parses and subsets Type 1 fonts with pdfTeX-compatible MD5 subset tags, caches parsed `pdftex.map` tables in the cache directory, and supports font expansion and protrusion. When no cached output PDF is available, `pdffont::T1Ahead` subsets Type 1 fonts in parallel across worker threads (`RSTEX_FONT_THREADS`).
- **Parallel PNG encoding (`spec.rs`):** Starts `write_png` work on background threads when `\pdfximage` encounters a PNG and collects results at `write_image`.
- **Output stream cache (`outcache.rs`):** Indexes deflated streams from the previous PDF (`outcache/HASH.oc`) by 128-bit input+level hash, byte range, and checksum, reusing unchanged content streams, Type 1 font programs, `/ToUnicode` CMaps, and PNG streams directly before truncating the output PDF (`RSTEX_NO_OUTCACHE` disables).
- **SyncTeX (`synctex.rs`):** Emits oracle-identical SyncTeX text compressed as concatenated gzip members (one per sheet, level 1) via the deflate worker pool so `gzread` reads them transparently as a single stream.

## `commute`

`crates/commute` implements `tikz-cd` layout geometry according to [`docs/TIKZCD-SPEC.md`](TIKZCD-SPEC.md) with no engine dependency.

- **In-engine fast path (`native.rs`):** `\usepackage{tikz-cd}` still loads the real package so all PGF/TikZ/xcolor/graphicx commands remain available. `\tikzcd` and `\endtikzcd` are armed via `CD_ARMED`. When reached at `main_control`, `native_read` looks ahead without mutating engine state, verifies versioned package/macro/register guards (`native_table.rs`, inspectable via `rstex --check-tree`) and cell/label token safety (`native_vet`), typesets cells and labels through the real TeX loop, computes geometry in `crates/commute`, and inserts standard `\pdfliteral` / `\pdfcolorstack` nodes so the page content stream matches real PGF. Any unsupported construct declines cleanly to real PGF; errors or post-hoc incompatibilities trigger a transparent restart with the path disabled (`--no-commute` / `RSTEX_NO_COMMUTE=1` disables).
- **Standalone CLI (`crates/commute-cli`, `session.rs`):** Uses the same engine and library to render standalone diagrams into cropped PDFs and path-based SVGs (with glyph outlines extracted from Type 1 PFBs via `crates/fontfile/src/outline.rs`). See [`docs/COMMUTE.md`](COMMUTE.md).

## Platform support

64-bit little-endian Linux, macOS (`arm64` and `x86_64`), and Windows (`x86_64`) are supported. All OS-specific code is isolated to `crates/engine/src/platform/` and `crates/kpse` (enforced by `crates/engine/tests/foundation.rs`). All platforms produce byte-identical PDFs for identical inputs.

| Concern | Linux | macOS | Windows |
|---|---|---|---|
| Lazily zeroed POD memory | `mmap(MAP_NORESERVE)` + selective `MADV_HUGEPAGE` | `mmap(MAP_ANON)` (16 KiB pages on arm64) | `VirtualAlloc(MEM_RESERVE)` + vectored exception handler committing 2 MiB chunks |
| I/O into POD memory | `read` or private `mmap` | `read` or private `mmap` | `commit_range` + `ReadFile`/`WriteFile` (no file mappings) |
| C runtime | `+crt-static` | dynamic | `+crt-static` |
| Local time | `localtime_r` | `localtime_r` | `SystemTimeToTzSpecificLocalTime` |
| `\write18` | `sh -c` | `sh -c` | `cmd.exe /c` (`%COMSPEC% /c` for pipes) |
| Cache directory | `$XDG_CACHE_HOME/rstex` or `~/.cache/rstex` | `~/Library/Caches/rstex` | `%LOCALAPPDATA%\rstex\cache` |
| File identity | size, mtime, ctime, inode | size, mtime, ctime, inode | size, mtime (content hashed for validation) |
| TeX tree discovery | `RSTEX_TEXMF` -> `kpsewhich` -> standard paths | `RSTEX_TEXMF` -> `kpsewhich` -> MacTeX paths | `RSTEX_TEXMF` -> `kpsewhich` / `initexmf` -> standard paths |

For unindexed trees (`TEXMFHOME`), `crates/kpse` caches directory listings keyed on directory timestamps (`kpse-dirs-1`) and uses `O_PATH` descriptors on Linux (with `/proc/self/mounts` change detection) to avoid repeated path walks.

## Verification

Correctness is verified differentially against system `pdftex`/`pdflatex` (TeX Live 2026):

- **TRIP & e-TRIP:** `tests/trip/run_trip.sh` and `tests/trip/compare_trip.py`
- **Unit & integration tests:** `cargo test --workspace` and `tests/integration/run.py`
- **Corpus differential suite:** `tests/corpus/run.py` (side files, normalized logs, PDF content streams via `tests/harness/compare_pdf.py`, PDF structure, and raster diffs)
- **Snapshot, page-record, and output-cache gates:** `tests/corpus/snapshot/` (`run_snapshot.py`, `warm_equals_cold.py`, `pages.py`, `outcache.py`, `policy.py`) verifying byte-identical cold vs. restored outputs
- **Native diagram & `commute` gates:** `tests/cd/native/`, `tests/corpus/cd/compare_native.py`, and `tests/cd/compare_cli.py`
- **Full gate runner:** `tests/gate.sh`
