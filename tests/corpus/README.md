# Corpus runner

`run.py` compiles a document set with the pdfTeX oracle and with a candidate engine and reports, per entry, whether they
agree and where they first differ. Results are always a pass count over a stated denominator. A hand-picked set proves little, so
this runner is built for a large corpus nobody tuned the engine against: an entry that cannot be compared stays listed, with the reason.

Python standard library only, plus `pdftex`, `pdflatex`, `bibtex`, `makeindex`, `qpdf`, `pdftoppm` and `tests/harness/compare_pdf.py`.

```sh
R="python3 -I tests/corpus/run.py"
$R prepare                                      # compile every entry twice with the oracle, classify, cache
$R compare --engine W                           # the gate: both modes, every level, with W as below
$R smoke --engine E                             # bring-up: under a minute, 30 entries, one line per failure. Not the gate, and it says so
$R compare --engine E --bringup --tier standard # the first months of an engine: last pass, no L1, L6 or log gate. Not the gate either
$R compare --engine E --only-failed-last-run
$R compare --engine E --resume                  # continue the latest run after an interruption
$R boxlog ladder/13-hyperref --engine E         # L2 on demand: first differing box-log line
$R bench --engine target/release/rstex -n 5 --cpu 3 --max-load 2
$R coverage --trace-sample 50
$R report                                       # reprint the latest compare summary
$R selfcheck                                    # prove the runner can pass and can fail

python3 -I tests/corpus/mutate/matrix.py        # 65 realistic engine bugs through the real compare: are they caught?
python3 -I tests/corpus/audit.py                # which entries are vacuous or duplicates; compare's "substantive" line reads this
python3 -I tests/corpus/census.py pdf           # and ops, nodes, type1, report: what the corpus never exercises
python3 -I tests/corpus/snapshot/run_snapshot.py --check-mutants     # the preamble snapshot group, and that it fails when it should
python3 -I tests/corpus/snapshot/warm_equals_cold.py --engine W --check-mutants    # the output cache's wrong caches: the last PDF in its place
python3 -I tests/corpus/snapshot/pages.py gate --engine BIN [--keep-pdf]    # page records, with no last PDF and with it
python3 -I tests/synctex/resumed.py --engine BIN   # what TeX Live's synctex answers on the file of a run from a record, against a cold run's
python3 -I tests/corpus/snapshot/pages.py reclaim --engine BIN   # on a build with the feature tight_heap: a heap that runs out of bump space, resumed
python3 -I tests/corpus/cd/compare_native.py check-negative          # the native diagram gate
python3 -I tests/corpus/cd/compare_native.py floor-check --engine E   # that fewer diagrams on the path than native_floor.json says fails
python3 -I tests/corpus/table.py                # the tables in the last section of this file
python3 -I tests/corpus/test_lognorm.py         # lognorm.py's fingerprint hides the banner and nothing else: after a change to lognorm.py
```

`RSTEX_ORACLE_DIR=<bin of another TeX Live> RSTEX_CORPUS_TARGET=<its own directory>` compares against that TeX Live: its programs come first on `PATH`, and `known_divergences.txt`, whose reasons are about Arch's pdfTeX, is not read.
The engine under test needs formats built by the same binary: see "How a candidate is invoked" below.

`run.py` runs under `python3 -I`, as its shebang does, because it reads logs and manifests that come from downloads.

## How a candidate is invoked

Exactly like pdflatex, with these arguments and nothing else:

```
ENGINE [--engine-arg...] -fmt=pdflatex -interaction=batchmode -no-shell-escape -output-directory=DIR [-jobname=J] [entry args] main.tex
```

- `-fmt=pdftex` for plain entries, `-ini` in place of `-fmt` for `ini` and `ini-format` entries. An entry can name another format: 33 regression tests under `required/graphics` and `required/firstaid` pass `-fmt=latex`, the DVI format. A wrapper that finds an engine's own formats has to map that name as well, or those 33 fail with no log.
- The current directory is the entry's `cwd`, stdin is `/dev/null`, stdout and stderr go to a file kept on failure.
- L1, L2, L6 and traces replace `main.tex` by a first line that sets parameters and then `\input "main.tex"`. That moves `\everyjob` before the log opens, so those logs are only compared with each other, never with the main log.
- `--fls` adds `-recorder`.

rstex cannot read the installed formats, which are the oracle's gzip files. A first run builds its own, `pdflatex` and `pdftex` only, in its cache directory, and a compare gives every work directory an empty one (`XDG_CACHE_HOME` below), so a plain binary would build its format once per entry. The engine under test, `W` in the commands of this file, is therefore a wrapper around the binary, `BIN`. Build the three formats once with `BIN`, each in a directory of its own:

```sh
(cd fmt && BIN -ini -jobname=pdflatex -progname=pdflatex -translate-file=cp227.tcx '*pdflatex.ini')
(cd fmt-pdftex && BIN -ini -jobname=pdftex -progname=pdftex -translate-file=cp227.tcx '*pdfetex.ini')
(cd fmt-latex && BIN -ini -jobname=latex -progname=latex -translate-file=cp227.tcx '*latex.ini')
```

`W` is then a `sh` script that replaces `-fmt=pdflatex` by `-fmt=D/fmt/pdflatex -progname=pdflatex`, with `D` the directory that holds the three, `-fmt=pdftex` and `-fmt=latex` likewise, and execs `BIN` with the rest. `wrapper()` in `tests/cd/native/new_profile.py` writes such a script, for the binary that tool builds.

The environment is built from nothing but `PATH` and `HOME`:

| Variable | Value | Why |
|---|---|---|
| `SOURCE_DATE_EPOCH`, `FORCE_SOURCE_DATE`, `TZ`, `LC_ALL`, `LANG` | `1700000000`, `1`, `UTC`, `C`, `C` | Determinism |
| `openout_any`, `openin_any` | `p`, `p` | Untrusted documents. `"trusted": true` leaves `openin_any` at its default |
| `MKTEXTFM`, `MKTEXPK`, `MKTEXMF`, `MKTEXTEX`, `MKTEXFMT` | `0` | It would write outside the work directory, and rstex ports only `mktexpk`. A document needing it fails on the oracle, visibly, and the candidate must fail the same way. `tests/integration/pdffont/pk_mktexpk*` runs `mktexpk` on both |
| `TEXMFHOME`, `TEXMFVAR`, `TEXMFCONFIG` | an empty directory | A file in the user's own trees shadows the distribution's for every later run, and no oracle cache can see that. It happened: a stray `mktextfm` left a `cmr10.tfm` in `~/.texlive` |
| `XDG_CACHE_HOME`, `RSTEX_CHECKPOINT_POLICY=always` | an empty directory per work directory, candidates only | So a compare judges a cold run, which also writes a checkpoint, however small its preamble, and min-of-N in bench is not the time of a snapshot restored from the run before. Restored runs are judged in `snapshot/` |
| `TEXINPUTS` | the entry's `texinputs`, then the default | Only if the entry has any |

Every TeX run happens in `target/corpus/w/<16 hex>/o`. All these paths have the same length, so TeX wraps its log at the same columns
for the oracle and the candidate, and a masked path leaves comparable lines.

## What a change to the engine runs

These run before a change to the engine is merged, on the binary `BIN` and its wrapper `W`, with `-j N` where a tool takes it. Of these, CI runs only `cargo test` and the integration cases.

```sh
cargo test --workspace --no-fail-fast
python3 -I tests/integration/run.py --engine BIN --timeout 120     # BIN by the name rstex: the cases see the program's name
cargo build --release -p rstex --features rstex-engine/checked --target-dir target/checked
python3 -I tests/trip/compare_trip.py target/checked/release/rstex   # TRIP and e-TRIP, on a build that checks every array index
python3 -I tests/corpus/test_lognorm.py
python3 -I tests/corpus/run.py compare --engine W --run-id CHANGE --raster none --mode both --box-log always --timeout-scale 5 --filter '^(ladder/|user/|arxiv/math\.AG/|local/sga3/SGA3-English$)'
python3 -I tests/gate_verdict.py target/corpus/runs/CHANGE/results.jsonl   # also fails a nondeterministic row, which compare's status lets pass

# The native diagram path, DESIGN section 10: about half an hour
C="python3 -I tests/corpus/cd/compare_native.py"
$C floor-check --engine W
$C geometry --engine W --engine-arg=--commute-report --show 40 --floor tests/corpus/cd/native_floor.json
$C streams --engine W
$C documents --engine W --floor tests/corpus/cd/native_floor.json
$C whole --engine W
python3 -I tests/cd/native/run.py --engine W
python3 -I tests/cd/native/adversarial/run.py --engine W
python3 -I tests/cd/native/adversarial/cost.py --engine W
S="python3 -I tests/corpus/snapshot/warm_equals_cold.py --engine W"
$S --path-on --filter '^(ladder/|user/)'

# The output cache, DESIGN section 9
python3 -I tests/corpus/snapshot/outcache.py --engine BIN
RSTEX_CRITIC_ENGINE=BIN python3 -I tools/prof/critic/oc_adv.py
$S --keep-pdf
$S --keep-pdf --path-on --fls --filter '^(ladder/|user/)'
$S --check-mutants

# The native \pickup@font
python3 -I tests/native_font/run.py --engine W
python3 -I tests/native_font/run.py --engine W --corpus '^(ladder/|user/|manuals/microtype/|local/sga3/SGA3-English$|arxiv/math\.AG/)'

# The memo of expansions
python3 -I tests/native_font/run.py --engine W --lever case_memo
python3 -I tests/native_font/memo_fuzz.py --engine W
python3 -I tests/native_font/run.py --engine W --lever case_memo --corpus '^(ladder/|user/|arxiv/math\.AG/|arxiv/math\.CT/2503\.22699v1$|stacks/algebra$|local/sga3/SGA3-English$)'

# SyncTeX, and an editor's flags in F
F='-synctex=1 -interaction=nonstopmode -file-line-error -recorder'
python3 -I tests/synctex/run.py --engine W
python3 -I tests/synctex/documents.py --engine BIN --docs 'ladder/*,user/*'
python3 -I tests/synctex/resumed.py --engine BIN --docs 'ladder/*,user/*'
$S --synctex --filter '^(ladder/|user/)'
$S --synctex --path-on --fls --keep-pdf --filter '^(ladder/|user/)'
python3 -I tests/corpus/snapshot/pages.py session --engine BIN --doc arxiv/math.AG/1912.07119v3 --steps 8 --flags "$F"   # and --doc user/main
python3 -I tests/corpus/snapshot/pages.py verify --engine BIN --docs 'ladder/17-class-scrbook,arxiv/math.AG/1912.07119v3' --flags "$F"

# Page records and the preamble checkpoint, DESIGN section 7
python3 -I tests/corpus/snapshot/pages.py gate --engine BIN
python3 -I tests/corpus/snapshot/pages.py gate --engine BIN --keep-pdf
$S --filter '^(ladder/|user/|arxiv/math\.AG/)'
# and the tables of checkpoint/pages/iso.rs against what the engine leaves in a node: a build with the marks, which wants no note
cargo build --release -p rstex --features rstex-engine/stale_marks --target-dir target/stale-marks
python3 -I tests/corpus/snapshot/pages.py walk --engine target/stale-marks/release/rstex
python3 -I tests/corpus/snapshot/run_snapshot.py --engine W --cold-engine "W --no-snapshot"

# Runs until stable, and builds killed at random
python3 -I tests/until_stable/run.py --engine BIN
python3 -I tests/until_stable/kill.py --engine BIN --kills 20 --mode lemma --mode chain --check
```

## Manifests

JSON files in `manifests/`. All `*.json` are loaded by default. `*.local.json` is gitignored and holds entries that read the owner's
private documents; those documents are never copied into the repo. A misspelt field, a duplicate id or a missing manifest is an error.

```json
{
  "source": "ladder",
  "description": "free text",
  "defaults": {"passes": "auto", "l6": true},
  "exclusions": [{"what": "...", "why": "..."}],
  "entries": [{"id": "ladder/13-hyperref", "tier": "smoke", "main": "tests/ladder/13-hyperref.tex"}]
}
```

`exclusions` states a bound on coverage. It is printed with every report. Each entry overrides `defaults`:

| Field | Default | Meaning |
|---|---|---|
| `id` | required | Unique. Used by `--filter`, `boxlog` and the result files |
| `source` | manifest `source` | Reports group by it |
| `tier` | `standard` | `smoke`, `standard` or `full`. `--tier T` selects T and the tiers below it; `--tier-exact` only T |
| `mode` | `latex` | `latex` (pdflatex format), `plain` (pdftex format), `ini`, `ini-format` |
| `fmt` | by mode | Another format name, such as `etex` |
| `main` | required unless `first_line` | Absolute, `~/`, or repo-relative |
| `cwd` | directory of `main` | Where TeX runs |
| `first_line` | none | Literal first line instead of a file, such as `*pdflatex.ini`. Needs `jobname` and `cwd` |
| `prelude` | empty | TeX run before the main file, on both sides, such as `\pdfsetrandomseed 42 `, which makes a nondeterministic document comparable |
| `jobname` | stem of `main` | |
| `texinputs` | `[]` | Extra search directories, before the default path |
| `env` | `{}` | Extra environment. `@OUT@` in a value is replaced by the output directory of the run |
| `args` | `[]` | Extra engine arguments, on both sides |
| `bib` | `none` | `none`; `bibtex` (run after pass 1); `auto` (run if the `.aux` has `\bibdata` and no `.bbl` ships beside the document); `{"bbl": PATH}` (a precomputed file, in place before pass 1) |
| `index` | `none` | `makeindex` runs after pass 1 if there is an `.idx` |
| `seed_files` | `{}` | `{relative output path: source path}`, in place before pass 1 |
| `passes` | `auto` | An integer, or `auto`: stop when a pass leaves every side file unchanged, at most `max_passes` |
| `max_passes` | 6 | |
| `timeout` | 300 | Seconds per TeX pass. The candidate gets this times `--timeout-scale` |
| `expected_class` | `normal` | `normal`, `oracle-fails`, `nondeterministic`. A mismatch with what the oracle did is reported. A `nondeterministic` label survives two runs that happen to agree |
| `compare` | `pdf`, or `log` for ini modes | What the entry is judged on |
| `l6` | `false` | L6 on this entry |
| `gate_log` | `false` | A normalized log difference fails this entry. Implied when there is no PDF |
| `trusted` | `false` | Our own documents that read `../`. Leaves `openin_any` at its default |
| `mirror_dirs` | `[]` | Subdirectories to create in the output directory. Rarely needed: `\include` into a subdirectory is detected from the log and retried |
| `excluded` | none | A reason. The entry is not compiled, and it stays in every report |
| `notes` | none | Free text, carried into the results |
| `log_normalize` | `default` | `l3build` judges the log in the form of l3build's `normalize_log`, see below. Only for the LaTeX team's regression tests |
| `index_style` | none | `makeindex -s` style, such as `gind.ist` |
| `judge_failure` | `false` | A run that ends without a PDF is itself the behaviour under test: the entry stays `normal`, and the candidate must fail with the same log and exit status. A timeout or a signal stays `oracle-fails` |
| `units` | none | A batch entry: the names of what its pages exercise, in page order. The summary counts units as well as entries, and a divergence names the unit, from the page or from the last `[[unit NAME]]` line in the oracle's log |

## Generated coverage tests

`manifests/coverage.json` reaches everything instead of sampling. The generators are in `gen/`, and the documents go to `target/corpus/gen/`, which is not committed, so on a fresh
checkout run this before anything reads the manifest:

```sh
python3 -I tests/corpus/gen/all.py                # about 15 s when its plans are cached, some minutes from nothing
R prepare --manifest tests/corpus/manifests/coverage.json -j 8
python3 -I tests/corpus/gen/reach.py              # which primitives the oracle logs show as reached
```

| Category | One entry is | Judged on |
|---|---|---|
| `coverage/pkg/X`, `cls/X` | `\usepackage{X}` for every `.sty`, `\documentclass{X}` for every `.cls`, under `tex/latex` and `tex/generic` | log and PDF |
| `coverage/babel-option/X` | `\usepackage[X]{babel}` for every language file | log and PDF |
| `coverage/babel-provide/X`, `babel-ini/X` | The same language through `provide=*`, and each locale `.ini` through `\babelprovide` | log and PDF |
| `coverage/font/table-N`, `mapline-N` | 50 fonts that have a `.tfm`, one page per font with the whole character table, found through `pdftex.map` and again through `\pdfmapline` | log and PDF, per unit |
| `coverage/font/notfm-N`, `stub-N` | The fonts with no `.tfm`: `\font` must fail the same way, and then the table again on a stub `.tfm`, so their `.pfb` and `.enc` are really read | log and PDF, per unit |
| `coverage/font/expansion-N` | Font expansion and protrusion on a sample | log and PDF, per unit |
| `coverage/font/alone-NAME` | A font that shares a PostScript name with an earlier map entry but has its own font file. pdfTeX shares one descriptor between such entries, so in a batch that file would never be read | log and PDF |
| `coverage/prim/NAME` | One per primitive: what it reports about itself, value edges, the standard scenario under several values, hand-written probes with their error paths | log and PDF |
| `coverage/prim-value/NAME=V` | A setting that is fixed once output starts, one document per value. `pdfoutput=0` is the DVI path; the `.dvi` compares as a side file | log and PDF |
| `coverage/prim-bare/NAME` | The primitive bare in each mode: the "You can't use" paths and their recovery | log |
| `coverage/prim-image/KIND` | JPEG, PNG and PDF inclusion | log and PDF |
| `coverage/prim-fatal/...` | Paths that end the job, each alone | log and exit status |
| `coverage/prim-ini/...` | INITEX: compatibility mode, `\patterns`, `\dump` | log |
| `coverage/fuzz/NNNNN` | A seeded random document, full tracing | log and PDF |
| `coverage/stress/NAME` | Scale and limits; also a performance case: `R bench --filter coverage/stress` | log and PDF |
| `extra/...` | `manifests/coverage-extra.json`, from `gen/extra.py`: all eight math styles, word lists, every pattern file, `\\meaning` of every name, real format builds, PDF features. See below | log, and PDF where there is one |

`"judge_failure": true` is set throughout: a package that does not load on the oracle stays in the set and the candidate must fail with the same message. The 200 `standard` entries are spread
over every category; the rest are `full`.

**Probes run to their end.** A probe that ended the job early would hide everything after it and leave no PDF. So `gen/primitives.py` bisects each probe on its prefixes against the oracle, finds the block
that ends the job, takes it out, and makes it an entry of its own in `prim-fatal`, holding everything before it and that block. The answer is kept in `target/corpus/gen/prim-plan.json` by
content hash. `gen/fonts.py` does the same for fonts by compiling each one alone once, in `target/corpus/gen/font/plan.json`, and a failure has to repeat to count.

**The fuzzer** (`gen/fuzz.py`) has its own generator, SplitMix64, so a seed gives the same document on any Python: `python3 -I tests/corpus/gen/fuzz.py 17` prints one. Termination holds by construction: a macro
only calls lower-numbered macros, the expansion cost of each is tracked and bounded, and an output routine adds material a bounded number of times. `all.py --seeds N` runs more. A
failing case shrinks with:

```sh
python3 -I tests/corpus/gen/shrink.py --engine target/release/rstex --id coverage/fuzz/00012 --out small.tex
```

That is delta debugging over lines, with both sides invoked as here, while the normalized logs or exit status still differ. `--contains TEXT` and `--same-line` hold it on one failure when a case has several.

## Regression tests, in l3build's form

`manifests/public.json` runs the LaTeX team's own suites: every `.lvt`, `.pvt` and `.lit` of `latex3/latex2e`, `latex3/latex3`, and of hyperref, pgf, beamer and siunitx, at
the commits matching what is installed. The reference is the oracle's log on this machine, not the `.tlg` in the repository: those target other engines and a format built from the tree.

These entries set `"log_normalize": "l3build"`, `"gate_log": true` and `"judge_failure": true`, and they follow `l3build check` where it matters for a pdfTeX run:

| What | l3build | Here |
|---|---|---|
| Test directory | Flat copy of support files, test support and tests | The same, in `refs/corpus/l3build/<suite>/` |
| Log width | `max_print_line=9999`, `error_line=79`, `half_error_line=50` | The same, through `env` |
| Clock | `SOURCE_DATE_EPOCH=1463734800`, forced | The same |
| Passes | Up to `checkruns` | `"passes": "auto"`, `"max_passes"` is `checkruns` |
| Search path | Current directory, which is also the output directory | `TEXINPUTS=@OUT@:`, so `\IfFileExists` finds what the test wrote |
| Format | Built from the tree, with its own `hyphen.cfg` | The installed one |
| `-translate-file=ascii.tcx` | Yes | No. The candidate does not implement TCX. The form turns the top half into `^^xx` itself, which is one to one |
| `-interaction` | `nonstopmode` | `batchmode`, like every entry here |

The form is a port of `normalize_log` in `l3build-check.lua`, keeping the rules that can fire on a pdfTeX log: only the text between `START-TEST-LOG` and `END-TEST-LOG`, no `OMIT`...`TIMO`, lines rejoined, paths, dates, versions, line numbers and register numbers masked. The output directory counts as `.`.

Each of those masks hides something an exact port would reproduce anyway, so `compare` also measures the whole log in the default form. A difference there goes in the note, and it gates as `differs-structure-only` under `--gate-log`. A log with no `START-TEST-LOG` has no test body, and an empty form would pass, so it is judged whole instead.

`public/check_normalize.py lua` runs the port against `rewrite_log` from the installed l3build on every prepared log. `public/check_normalize.py tlg` compares the oracle's normal form with each suite's `.tlg`, which shows the tests really ran as they were meant to.

To select this source, use `--manifest tests/corpus/manifests/public.json`. Its entries have sub-sources (`public-stacks`, `public-latex2e-tests`, `public-books`, ...), so reports split by them. `public/gen_manifest.py` writes the manifest, `public/fetch.py` downloads what `public/sources.json` pins into `refs/corpus/`. Run them in that order to rebuild everything.

## Stages

**`prepare`, the oracle.** Compile with `pdflatex` or `pdftex` for the required passes, with `-recorder`, from an empty directory, twice, in
two different directories.

- *Oracle directory:* `target/corpus/oracle/<slug>/<config hash>-<closure hash>/`. The configuration hash covers the entry's fields, the
  oracle binary and the determinism settings. The closure hash covers the content of every file in the `.fls` of every pass (TDS files, the
  format and `texmf.cnf` included), the names in `cwd`, and `.bib`/`.bst` in `cwd` when bibtex runs. A later run re-hashes these
  and reuses the directory only if nothing moved.
- *Contents:* `final/` (PDF, log, `.fls`, side files), `pre_last/` (side files as they were before the last pass), `gen/1/` (bibtex and makeindex
  output), `seed/`, `meta.json`, and cached `l2/`, `raster-*.json`, `trace.json`.
- *Bibliography:* the system `bibtex` and `makeindex` run here only. A candidate gets their output replayed at the same point.
- *Classes:* `oracle-fails` when both runs fail (timeout, signal, or no PDF with an error). `nondeterministic` when the two runs differ in pass
  count, side files, or PDF after normalization; or in the log, where the log is what is judged. Otherwise `normal`. An entry with TeX errors
  and a PDF is `normal`: error recovery is behaviour to reproduce. An entry with no pages of output and no error is `normal` too, and is judged on its log.
- *Failures:* a failure is recorded and cached, never deleted. `--retry-oracle-fails` recompiles it; `--force` recompiles everything.

**`compare`.** With `--mode last-pass` (the default) the candidate starts from `pre_last/` and does one pass, so both sides read the same
`.aux`. With `--mode from-scratch` it does the oracle's number of passes by itself, from `seed/`, with `gen/1/` replayed after pass 1. `both` does
both, and reports them separately.

By default every level below runs, in both modes.  Each default exists because `mutate/matrix.py` found a real bug class that passes without it: a 1 sp glue error shows only in L2, a macro nothing uses only in L1,
a stale `.aux` only from scratch, a wrong line number in a message only in the log.  `--bringup` turns them off for the first months of an engine, and the summary says so in capitals.

| Level | What | How | A difference means |
|---|---|---|---|
| L0 | Every side file, bytes; that the candidate wrote what the oracle wrote in its last pass; `.fls` with `--fls` | sha256, first differing line; restored files carry a marker mtime | `differs-structure-only` |
| L1 | What each macro and register became: `\tracingassigns=1 \tracingrestores=1` | Instrumented pass, entries of at most `--l1-max-ms` per pass | `differs-structure-only` |
| L2 | Box dumps under `\tracingoutput` with depth and breadth maximised | Instrumented pass; `boxlog ID` on demand | `differs-structure-only` |
| L4 | Normalized page content, images and forms with their dictionaries | `compare_pdf.py --no-raster` | `differs-content` |
| L5 | Every page attribute and resource, Info, catalog, the outline tree with back links, dests, fonts, page tree, trailer | `compare_pdf.py` | `differs-structure-only` |
| L5 container | PDF header, xref kind, object count, object streams, which streams are compressed, objects nothing refers to, `qpdf --check` | `compare_pdf.py` | `differs-structure-only` |
| L6 | Bytes under `\pdfcompresslevel=0 \pdfobjcompresslevel=0 \pdftrailerid{}` | Instrumented pass; turn off with `--no-l6` | `differs-structure-only` |
| L7 | `pdftoppm -r 100`, every page | Hash per page from one streaming process, oracle hashes cached | `differs-content` |
| log | Whole log, normalized | Always measured; off with `--no-gate-log` | `differs-content` where the log is what the entry exercises, otherwise `differs-log-only` |
| exit | Exit status | | `differs-structure-only` |
| source | No new file in the entry's `cwd` | Names before and after the run | `differs-structure-only` |

**The instrumented pass.** One extra pass per entry on each side, from `pre_last/`, with all of L1, L2 and L6 turned on at once, so they cost one compile and not three, and with `max_print_line=1000000`. The log can reach hundreds of MB (450 MB for a 400-page Stacks chapter, over 1 GB for a paper that loops in pgfmath), so only a hash stays in the oracle directory, computed in a process of its own by `lognorm.py`, with each engine's banner left out of it (`test_lognorm.py`); a difference makes a new oracle run to find the first differing line, so a log that agrees costs no run of the oracle. The oracle runs it twice: a trace can move between clean runs where the page does not, and such an entry's L1 and L2 say `unavailable`, with the count in the summary. If the prelude changes the oracle's exit status the levels are `unavailable` too. L1 is left out where the oracle takes more than `--l1-max-ms` (2000) of CPU per pass, but on an entry of the accepted list; the summary counts those entries. CPU and not wall clock, so that what L1 judges does not follow how busy the machine was when the oracle was prepared; it does follow how fast the machine is, and a shared core costs CPU too. So two machines judge different entries. A file over the 2 GiB limit also leaves that entry's levels `unavailable`.

L6 reports `equal`, or `equal-masked` when the only difference is the version string in `/PTEX.Fullbanner` or `/PTEX_Fullbanner`, `(rstex)` for the oracle's, with the xref offsets its length moves, since an engine with
its own banner cannot avoid that. Such an entry is `identical`, and the summary counts the two apart. A mask hides the offsets, so `equal-masked` also needs `qpdf --check` to say nothing of the candidate that it does not say of the oracle: an included PDF can bring its own faults, and the oracle copies them too. A banner a document copies somewhere else,
hyperxmp's metadata for one, or its CRC in `\pdfuniqueresname`, is no longer only that string: those entries are on `known_divergences.txt`. The mask takes exactly `(rstex)`: any other string in that place, or a cross-reference table left as it was, is a difference, and `banner-other-string` and `banner-stale-table` in `mutate/bugs.py` show that. A build with the feature `oracle-banner` has the oracle's string, so a compare of it, through a wrapper with formats it built, must find no `equal-masked`: a document's L6 is plainly `equal` or `equal-inflated`. A document can turn compression back on after the prelude, as `pdfx` and `hyperxmp` do, and then L6 would be comparing deflate output; `\pdfobjcompresslevel=3` puts the banner in an object stream, which moves its index. So where the bytes differ and a stream is compressed, both files are compared again with their streams decompressed, and with each `/Length`, `/First`, object-stream index and cross-reference stream masked. Agreement there is `equal-inflated`, under the same condition on `qpdf --check`. A `/ModDate` of a file the run itself wrote and embedded is the time of the run, which `FORCE_SOURCE_DATE` does not pin: if that is all L5 finds it does not count, and L6 masks it too, for any embedded file. `\pdffilemoddate` itself is compared on the integration cases.

**What the PDF comparison does not judge, on purpose:** object numbers, `/ID`, subset tags, deflate bytes and level (DESIGN section 9 picks its own levels, so only compressed or not is compared; L6 sees numbering and tags). Dates count, because both sides run under one clock.

Log normalization removes the banner, the `%&` and `\write18` notes, the output directory, the memory and PDF statistics, the byte count of the
output file, the program name in `!pdfTeX error:` and `pdfTeX warning:` messages along with the line wrap that name moves, and in format builds the dump statistics. L2 compares only the dumps themselves, from `Completed box being shipped out` to the blank
line ending each one, so a file path in a message cannot hide the first box difference.

## Results

`target/corpus/runs/<run>/` has `run.json`, `results.jsonl` (appended per entry; this is what `--resume` reads), and at the end `results.json`
and `summary.txt`. `--runs-dir` puts them elsewhere. A failing candidate's output is kept under `fail/`.

| Outcome | Meaning | Counted as comparable |
|---|---|---|
| `identical` | Every level that ran agreed | yes |
| `differs-content` | Page content, page count, raster, or the log where the log is judged | yes |
| `differs-structure-only` | Pages agree; L5, L0, L1, L2, L6 or exit status do not | yes |
| `differs-log-only` | Everything else agrees and the log does not: a line number in a message, a dropped warning | yes |
| `candidate-crash` | Signal, exit 100 or above, no PDF where the oracle made one, unreadable PDF | yes |
| `candidate-timeout` | | yes |
| `harness-error` | The tooling failed on this entry; a bug to fix here, not a pass | yes |
| `known-divergence` | It differs just as `known_divergences.txt` says, level by level, with a reason. It keeps its first divergence, and what it would have been in `differs_as`. A listed entry that differs otherwise keeps its `differs-` outcome, and `list_moved` says what the entry says and what it is now | no |
| `oracle-fails` | The candidate runs once, and must stop the same way, with the same log and exit status: otherwise `differs-log-only`, or `candidate-crash` if it crashes or hangs. If the oracle itself timed out, nothing is compared | no |
| `nondeterministic` | The candidate is run to catch crashes, but not compared | no |
| `excluded` | By the manifest, with its reason | no |
| `skipped` | Over the disk budget. Exit status 1, and `--only-failed-last-run` picks it up | no |

The printed summary has counts per tier and per source, `PASS mode: X / Y comparable entries identical`, the same with vacuous entries and duplicates out of the denominator
(`substantive:`, from `audit.py`), and every entry that is not identical with its first divergence: page and operator, then the box-log line. Identical entries are printed up to 100 and
are always in `summary.txt`.

Read a pass count by source. Of the 14,093 comparable entries, about 6,400 only load one package and typeset a line, 2,000 are fuzz cases, about 1,800 are regression tests judged on their log, about 1,900 are primitive, font and feature tests, 380 are diagram documents; what tests typesetting at length is the 1,533 real documents.

Exit status of `compare`: 0 when every comparable entry is identical, or differs just as the list says, and at least one entry really was compared. 1 otherwise. 2 for an empty selection, or a list not in its form.
130 when interrupted. A SIGINT kills the running candidates and those kills are not recorded; `--resume` runs those entries again. A resumed run must have the
same configuration, the same engine binary included, and an entry whose oracle changed runs again.

## The accepted list

`known_divergences.txt` holds, one per line, an entry that differs, what differs in it level by level in each mode, and a reason a reader can check, as `tests/integration/known_divergences.txt` does for the integration cases. A crash, a timeout or a tool error is never accepted. Its header has the form:

```
ID MODE:LEVEL=TOKEN,LEVEL=TOKEN... [MODE:...] REASON
coverage/fuzz/01698 both:L1=-1+1:4299917b80e332f9,L2=-1+1:42a94886bc10b419,log=-5+5:a497909255b6e0f5 wrap: a \vbox of 32776pt...
```

A token is `-N+M:HASH`: N lines of the oracle's and M of the candidate's from the first line that differs at that level to the last, and a hash of those lines, as in `tests/integration/run.py`. So any other change, in those lines or outside them, moves the limits or the text. The levels are L0, L1, L2, L4, L5, L6, `log`, in the form the entry is judged in, `log_strict`, the whole log of a regression test whose own form hides parts of it, and `exit`, whose token is the two statuses.

- **What is judged.** A level this run judges and the entry names has to give that token, and a level it does not name has to agree. Anything else fails, and the failure prints what the entry says and what it is now. A level a run leaves out, by `--box-log never` or `--no-l6`, or that the oracle cannot judge, since its trace moves between two clean runs, neither fails nor passes a line.
- **Which mode.** `both`, `last-pass` or `from-scratch`; a mode a line does not name has to agree. L1, L2 and L6 come from the one instrumented pass of an entry, which starts from the last pass's state and belongs to the last-pass row, so `local/sga3/ExposeVIII/SGA3-VIII` and `firstaid-bigfoot` say `last-pass:` and from scratch they are plainly identical. Under `--mode from-scratch` alone that pass runs on the from-scratch row, and is held to the same token.
- **L1 and the CPU limit.** `--l1-max-ms` depends on how fast the machine is, so an entry on the list has L1 run whatever the oracle takes, and L2 under `--box-log failed` too. Two machines judge the same levels of it. It is judged if the oracle can: 2 GiB of trace, or a trace that moves between two clean runs, leaves that level out on the machine it happens on. An entry not on the list stays under the limit: an L1 difference that only a faster machine sees is that machine's failure, and goes on the list, where it is then judged on all of them.
- **L7 has no token,** since pixels depend on the machine's poppler. A page may render otherwise only if L4 has another content for it, or L5 other attributes, or the document's fonts or structure differ. Anything else fails.
- **An entry that stops differing.** With no difference left at any level judged, a row is `identical`. The summary and `tests/gate_verdict.py` say `AGREES`, in capitals, with what the entry says, and it does not count against the run, as the build with the oracle's banner agrees on the banner entries by design. A row with some named levels agreeing and others not has moved, and fails.
- **What the machine puts there is out of the token,** `difftoken.py`: the home directory, the tree, the document's directory, the output directory and the engine's directory, each by a word of its own, so the length is gone too; TeX's wrapping, put back at `max_print_line`, with the new line that section 537 starts for a file name too long for the rest of the line, which a shorter path does not start; the rest of a trace line from the first path on, and any word that begins with a slash and is cut off by `\ETC.`, as a macro's text shows 32 tokens and so as much of a path as there is room for; and `\pdfuniqueresname`'s prefix in L6, the CRC of a job id that holds the date of the format, which is the day and the machine that built it. So the token passes over what follows a path in a trace line, and a level that differs only in such things has the token `-0+0:0000000000000000`, as the two entries that read their own `.fls` do at L1: anything else at that level gives another token.
- **What the two machines agree on.** Tokens were taken on 362 rows in a tree of 25 columns, and on the same rows in a tree of 9 and in one of 170, so output directories of 36, 64 and 205 columns, with another home directory, and the longest with formats of another date: all the same, and the list holds in each. The second machine cannot be run from here. Its records, `target/pc/corpus/pc-all-1.jsonl`, hold the first difference of each level and no token, and those are the same as here on every one of the 360 public rows, but for what the token leaves out, its home directory in the 2 harness entries and the prefix above in 2, the 5 entries it did not judge at L1 as the limit stood, and `coverage/fuzz/01698`, from an engine older than the page builder's wide sums.
- **Private entries** stay by id. The token is an HMAC under a key made from the document, so it carries no text, a short line's hash cannot be tried against a guess without the document, and with the document nothing is left to find out. `--show-differences` writes nothing for them.

To add a line: `compare --filter ID --tokens --show-differences DIR`, read what `DIR` has for each level, and write the line and why, in that form. A token on something nobody read is not a reason. A line that names no entry is an error when all manifests are loaded, unless the id is under `user/`, `local/` or `cd-local/`, which a checkout without that document cannot have. A line not in the form is an error always. `--known-list FILE` reads another list, `--no-list` none.

An entry on the list is judged on what differs and not on what it makes.  Where the oracle stops only because its main memory is full, the candidate stops there too, by `crates/engine/src/webmem.rs`, and then what comes after that stop is judged nowhere.  So the manifest has such a document a second time with `extra_mem_top` on both sides, and that one is judged like any other: `MORE_MEMORY` in `public/gen_manifest.py`.

## Timing

`compare` records wall-clock milliseconds for both sides, but the oracle's figure comes from `prepare` and the machine's load is whatever it was. Those
numbers are for spotting anomalies.

`bench` is the measurement: entries run one at a time, last pass from `pre_last/`, `-n` runs per side (default 5) in alternating order, the minimum kept. It
reports worst, p10, median, p90, best and geometric mean of `oracle_ms / candidate_ms`, plus total time and the median by CPU time, then the same by source and by size of the job. p10 means 90% of entries are at or
above it; p90 means 90% are at or below it.

- **Only right answers count.** An entry counts only if a compare run of this very binary (by hash) found it identical. Without such a run `bench` stops; `--allow-unverified` gets past that and the report says UNVERIFIED. A wrong answer can be fast.
- **The engine's cache is empty on every run.** `--keep-engine-cache` lets it persist and the report says WARM. The first run and the minimum are both reported, so a cache at work shows.
- **`--cold`** drops every file the compile reads, the engine included, from the page cache before every run, with `posix_fadvise(POSIX_FADV_DONTNEED)`, which needs no root. Pages another process has mapped stay. Default is a warm page cache, which measures the engine and not the disk.
- **`--all-passes`** times the whole job from nothing, as `latexmk` would run it.
- **A median over the corpus is not a claim about documents.** 6,400 of the entries load one package and typeset a line, so an unweighted median mostly measures process start and the format. Quote the by-size table, the totals, and the by-source lines.
- The selection is recorded and printed, so a number from `--filter` cannot pass as a number for the corpus.
- `--cpu K` pins both sides to one CPU. `--max-load L` waits until the 1-minute load average is under L before each entry; `--load-patience` bounds the wait, and the load seen is recorded per entry. Without `--max-load` the report says load was not controlled.
- The cost of spawning `/bin/true` is reported as a floor and not subtracted. It matters for claims near a millisecond.
- `-recorder` is not passed on either side.
- Entries that are not `normal` are excluded and listed. So are candidates that fail.

## Coverage

`coverage` aggregates the `.fls` of every oracle: classes, packages, fonts by kind, encodings, map files and file types, each set against what is installed
(`.cls`, `.sty`, `.tfm`, `.pfb`, `.vf` in `ls-R`, `.pfb` named in `pdftex.map`). Logs add pages, errors and box warnings.

Primitives come from a trace: `\tracingcommands=2` from `pre_last/`, with the log as a FIFO read live, so hundreds of MB never reach the disk. `--trace-sample N`
(default 50, stratified by source, seeded), or `--trace-all`. The list is `tests/primitives.json`. Each primitive ends up executed, not traced but mentioned in a loaded file, or neither.

Counts come from the `{...}` lines, and names without a backslash count too, because microtype sets `\escapechar=-1`. Conditional outcomes (`{true}`, `{case 2}`), characters and
pdfTeX's `{/path/x.enc}` notes are not commands. Lines the parser does not understand are reported, not dropped.

The blind spot is real: a primitive read as an internal quantity, such as `\the\pdflastobj`, prints nothing. So "not traced" does not mean "never used", and commands run only while a format
was built are not seen unless a format build is itself an entry. Tracing the real format build gives 19,392,987 commands.

## Bounds

Everything here is stated so that nothing is dropped silently.

- **File size:** `RLIMIT_FSIZE` of 2 GiB on every child. A document that exceeds it dies with signal 25 and lands in `oracle-fails` or `candidate-crash`.
- **Runaway orphans:** `RLIMIT_CPU` of 3600 s, for a TeX left behind when the runner itself is killed with SIGKILL. No core files.
- **Disk:** `--disk-budget-gb` (default 40) is checked at the start and every 50 entries. Entries past it are `skipped`. Compilation outputs are kept once, oracle run B only when it differs.
- **L7 pixel share:** computed for the first 5 differing pages, and the result says so. The list of differing pages is complete.
- **`.fmt` bytes:** not compared across engines, which lay out memory differently. Format builds are judged on the log, and on the `.fmt` existing.
- **bibtex:** runs once, after pass 1, on `<jobname>.aux`. Biber is not run. A biblatex document or one with several `.aux` bibliographies needs `{"bbl": PATH}` or `seed_files`. `bibtex` runs with `openin_any=r`, since `p` refuses the absolute path of the `.bib`.
- **The closure hash** cannot see a failed lookup except through the names in `cwd`. A new file elsewhere on the search path needs `--force`. The user's own TeX trees are out of it, see the environment above.
- **Sharing the cache.** `target/corpus/oracle/` is shared by every checkout that links `target/`. Paths under the checkout count as the main tree's in the key, and `refs/` and `target/` resolve to the main tree's, so checkouts share one oracle of an entry and a log prints the same paths; work directories take the real path of `target/`, so they have one length. So the key cannot say what this checkout would see, and `load_valid_oracle` asks two more things. Every input is hashed as this checkout has it, not as the checkout that made the oracle had it, so an edit here invalidates an oracle made elsewhere. And an oracle that found a directory of the entry's `texinputs` by way of a link is refused, since its log prints that other path. An oracle younger than a day is kept whichever key it has; a `run.py` older than this one deletes any other key, under a run in progress. A compare that ends in anything but identical on an oracle that has gone runs that entry once more, and the result records it under `retried`. An oracle from a run killed from outside, by signal 9 or 15, is not taken, and neither is an instrumented pass of the oracle kept from one: it says nothing about the document. `RSTEX_CORPUS_TARGET=DIR` gives a run a cache of its own. A worktree has no `*.local.json`, which git does not track, so `user/` and `local/` drop out of its selection with no word said: link the main tree's into its `tests/corpus/manifests/`.
- **`%&` first lines:** the L2, L6 and trace first line bypasses a `%&-translate-file` request in the document. `-fmt` is always explicit, so a `%&format` line is ignored throughout.
- **`.fls`:** the oracle always runs with `-recorder`. A document that reads its own `.fls` (currfile does) gets `-recorder` on the candidate too; otherwise only `--fls` adds it.
- **Stale side files:** a `.aux` or `.bbl` beside the document can be read by the first pass when the output directory has none. Both sides read it alike. `prepare` lists such entries.
- **The full macro trace** (`\tracingcommands` and `\tracingmacros`), 50 times the size of L1 here, is not part of this runner. Use it by hand once L1 has found the place.
- **Batch mode only.** Every entry runs under `-interaction=batchmode`, so nothing tests terminal output, its line wrapping or interaction other than through TRIP (`trip.fot`). A candidate's stdout is kept on failure and never compared.
- **SyncTeX is not compared here.** No entry runs with `-synctex`.  `tests/synctex` judges it, on documents of its own, the ladder and the user's documents, and `snapshot/warm_equals_cold.py --synctex` from a checkpoint.

## Self-check

`run.py selfcheck` runs the real CLI against `manifests/ladder.json`, `manifests/user.local.json` if present, and `fixtures/selfcheck.json`. The fixtures sit outside
`manifests/` so they never count toward a corpus denominator. It needs 5 minutes at `-j 4` and proves:

- The system pdflatex as candidate is identical on every entry, in both modes, at every level.
- A wrapper changing one word in the input is reported as `differs-content`, with a page and operator confirmed by `pdftotext` and by a direct `compare_pdf.py` run, and a box-log line in the same shipout.
- The accepted list holds: an engine whose difference is on a list of the self-check's own is accepted, one digit inside that difference or a new line away from it fails and prints the new token, an engine that agrees is identical and is said to, an entry the list does not name still fails, a level a run does not judge neither fails nor passes a line and fails once judged, a line for one mode does not accept the other, and a line not in the form is an error. What the machine puts in a line, by path length, wrapping, section 537 and a macro's 32 tokens, does not move a token.
- Each wrong candidate lands in its own bucket: signal, panic, no PDF, garbage PDF, hang, extra page, Info-only, aux-only, a side file never written, a file left in the source directory, an image dictionary, a page attribute and an orphan object (L5), a damaged cross-reference table, exit status, log, no log in the instrumented pass. A crash on a document where the oracle stops cleanly counts against the candidate; a clean failure there does not. A document that turns compression back on passes with another deflate and still fails on a changed word. Smoke passes pdflatex in under a minute, stays bounded when every entry hangs, and names the next command on a wrong page. Bench refuses unverified answers and does not count a cache hit as speed. The one check that reads a clock under load, a candidate slowed by 200 ms, can fail on a busy machine.
- `oracle-fails` and `nondeterministic` are recorded and stay visible.
- Selection, the oracle cache and its invalidation, resume after SIGKILL and SIGINT, the disk budget, bench against a candidate slowed by 200 ms, and the microtype trace trap work.
- Nothing changed under the private documents' directories.

## Can it pass while the output is wrong?

`mutate/matrix.py` runs 65 realistic engine bugs (`mutate/bugs.py`) through the real `compare`, under each set of flags. They are made three ways: TeX run before the document; a TFM with one kern or ligature changed, read by the real engine; a same-length byte edit of an uncompressed output, or for two of them the banner. A prelude goes through a copy of the main file, not the first line, and its traces in the log are undone, so a log comparison cannot "detect" the injection instead of the bug. A control with the injection and no bug has to come out identical, and so do four with rstex's own banner, `(rstex)` with the cross-reference table put right: in an ordinary file, under `\pdfmajorversion=2` and under `\pdfptexuseunderscore=1` where the key has an underscore, and in a file qpdf complains about on the oracle's side too. A bug that did not apply is reported as such.

Under the defaults every bug here is caught. Under `--bringup`, 14 are missed, and `matrix.py --profile bringup` names them. Deflate levels 1 to 9 are not in the list, because the design picks its own: only compressed or not is compared. Run `gen/extra.py` first: two bugs use its documents.

## Vacuous entries, duplicates, and what is never exercised

`audit.py` gives every entry a verdict and writes `target/corpus/audit/substance.json`, which the summary uses. Rules are in its header: a run that stops at load on a missing file, a regression test with nothing between its markers and no page, an empty run, the same output up to the entry's own name.

`census.py` looks for what `coverage` cannot see, each against a fixed list of what exists: node types and modes in a stratified sample, PDF structure in every oracle PDF, content operators in a sample, and every Type 1 feature in every `.pfb` the map file can reach. `gen/extra.py` writes tests for what it found missing: math in all eight styles by construction, `\showhyphens` over a word list, every pattern file through `\patterns`, `\meaning` of every name in the format and major packages, and PDF features by primitive.

**Line coverage.** All of this measures the oracle's output, and a node discarded before shipout leaves no trace. The answer that needs no list is to build rstex with `-C instrument-coverage`, run the corpus, and map the regions that never ran back to WEB sections, by way of the section numbers kept in the port. A section nothing executes is then a named gap, and it is a much sharper tool than anything here.

## The snapshot group

`snapshot/run_snapshot.py` is the gate for the preamble snapshot of DESIGN section 7. 372 cases, one group per kind of observation: configuration, lookups and shadow probes, reads, what earlier passes left behind, stat-like primitives, volatile reads, hard taint, the run's own writes, stacked files, what a restore has to bring back, runs with no output directory, the cache itself. Each changes the outside world between runs and asserts that the next run equals a cold compile in PDF bytes, normalized log, side files and exit status, and also what the terminal saw when the cold engine is the same program: `--cold-engine "ENGINE --no-snapshot"`. A case whose change a cold compile cannot see fails as VACUOUS, so a test that could not catch anything cannot pass. The cases of the cache group that have a protocol of their own hold a hostile or damaged file, a race, a kill in mid-run, no HOME and no space; they are for rstex only.

`--check-mutants` proves the group can fail: the system pdflatex must pass all of it, an engine that replays its first run must fail every visible change, and a real preamble dump by `mylatexformat` keyed on the preamble's text must fail where a naive snapshot would. The last gives a realistic idea of what an unsound snapshot gets wrong.

Three cases were traps for section 7 as first written, not for a bug in an implementation, and their `why` says how: `volatile/c-sys-copied-in-preamble`, `volatile/pgfmath-seed-used-in-body` and `read/tds-tree-same-stat`. Section 7 now says what is done about each.

A case tests a restore only if there was one, so each run also reports how many second runs and check runs really restored. rstex says so through `RSTEX_CHECKPOINT_TRACE`, and an engine with no cache reports none.

`snapshot/policy.py` asks when a run writes a checkpoint by itself, which everything else here sets aside with `RSTEX_CHECKPOINT_POLICY=always`: the first run of a small document only leaves a stamp, the second writes, a body edit or a touch is the same preamble, an edited one writes nothing until it stays, a long one writes at first sight, a sealed file that changes is a damaged one, and old files go when one is published. Every run there is also compared with `--no-snapshot`.

`snapshot/outcache.py` holds what a change to the world may do to the output cache of DESIGN section 9, each case against a run without it and with a bound on what it should have found, and what a run does by itself: the first index from the second sight of a PDF, nothing under `--no-snapshot`, and only the parts of the old file that the index names. `snapshot/warm_equals_cold.py --keep-pdf` leaves the last PDF in its place, and every stream of a warm run must then come from it, with the outputs of a cold run. `--check-mutants` shows that this fails, on six caches that are wrong on purpose: three take the wrong bytes with sums that pass, and three are right and find nothing.

`snapshot/warm_equals_cold.py` is the other half, on real documents: under `run.py compare`, every engine call runs cold, writing and warm from the same state of the output directory, and where that restored, once more with the file old enough, and then sealed, with no sum of the image. All must leave the same bytes, and compare then judges what the last of them left against the oracle. A compare runs the literal engine, so that says nothing of the native diagram path: `--path-on` takes it back on, keeps those runs equal, counts the diagrams on the path and judges nothing against the oracle, which `cd/compare_native.py documents` does. `tools/prof/warm.py` measures cold, writing and sealed.

## The native diagram gate

`cd/extract.py` takes every `tikzcd` from every document in the corpus, the arXiv sample and the owner's documents included, and writes one page per diagram under its own preamble: `manifests/cd.json` and the untracked `cd.local.json`. `cd/compare_native.py eligibility` asks `commute` which it handles. `geometry` is the gate of DESIGN section 10: box dimensions exactly, the text in order, and pixels at 400 dpi, where 0.05 bp is enough to fail; `check-negative` shows that. A diagram an engine declines to real PGF proves nothing about the native path, so the engine has to report those, with `--engine-arg=--commute-report`, and the tool states the share per source and the reasons.

`cd/compare_native.py streams` goes further for the diagrams that take the path: the content stream of each page, byte for byte against real PGF's. `documents` judges whole documents with the path on: the user's and the arXiv papers whose oracle loaded tikz-cd, with the whole log but for the figures that `compare_native.py statistics` names. `compare` itself runs with `RSTEX_NO_COMMUTE=1`, as it judges the literal engine.

`cd/compare_native.py whole` is `compare --path-on`, over every public entry whose oracle read `tikz-cd.sty` or the TikZ library, whichever source it comes from: L4, L5, L6, the log and those statistics, the side files and the exit status, in both modes. L1 and L2 do not apply, since a trace in a cell or a box dump makes a job give up the path. It reads `cd/known_path_on.txt`, a list in the form of `known_divergences.txt` below, and it fails if an entry there is no longer needed. A document's diagrams can all decline when `extract.py` takes them out of it, since a definition from the body comes before all of them there: 64 of `manuals/tikz-cd/tests/test-latex`, while 43 take the path in the document itself. So `geometry` and `streams` passing say nothing of those, and this does.

`tests/cd/native/run.py` holds a case for each requirement of the path, must-take and must-decline, in `cases/`, and in `state/` what a document can see after a diagram or in a cell, each case against the oracle on twelve counts, its log, exit status and terminal among them. `tests/cd/native/adversarial/run.py` holds some 8500 documents written to break the path: any fate is allowed, what takes the path is judged against the oracle, and what does not against the same engine with the path off, to the byte. `%%%% known` marks what is known to differ, and such a document fails if it comes out equal. `adversarial/cost.py` makes the path's checks slow on purpose, and fails if they grow by more than the document. The checks of this section take about half an hour together at `-j 8`, under a load of 20.

The `commute` command is compared by `tests/cd/compare_cli.py`, not by the gate: its PDF and its SVG, against `standalone` and real tikz-cd, for every diagram of `tests/cd` and a sample of the public manifest.

## Adding a source

Put downloads in `refs/corpus/<source>/` and write a manifest. A generator script lives outside the download directory and takes it as an argument. Never run anything from a download. Use `"passes": "auto"`
and `"bib": "auto"`, leave `trusted` off, and put what you cannot cover in `exclusions`.

## The `local` source

Every LaTeX document the owner already has, read in place. `manifests/local.local.json` is gitignored and comes from `gen_local_manifest.py`, in two phases:

```sh
G="python3 -I tests/corpus/gen_local_manifest.py --extra-root thesis=DIR"   # DIR stays out of tracked text, see tools/privacy_guard.py
S="python3 -I tests/corpus/gen_sga4_shim.py"
$S; $S --french                                 # stand-ins under target/corpus/, read from the owner's macro files
$G                                              # phase 1: every master
python3 -I tests/corpus/run.py prepare --manifest tests/corpus/manifests/local.local.json -j 8 --run-id local-1
$G --results target/corpus/runs/local-1/results.json --user-results RESULTS_COVERING_user.local.json    # phase 2
```

- **Masters** are found by content, and whatever else is a fragment. `target/corpus/local-sweep.json` lists each with whether a compiled master reads it.
- **Phase 2** marks a copy `excluded`, when its PDF apart from `/ID` and its private inputs by content equal an earlier entry's, assigns tiers, and records what the oracle did.
- **Stand-ins:** SGA 4 is written for LuaLaTeX, so both versions compile through generated macro files, with their sources unmodified. English uses `texinputs`. French uses `prelude`, because it reaches its configuration by a relative path, which a search path cannot intercept. `aurical.sty` is missing here, so the EGA parts get a one-line stand-in.
- **What the stand-ins do not show:** fonts, language and line breaks differ from what the owner reads. These entries test pdfTeX on this mathematics, and say nothing about how well SGA 4 renders on pdfTeX.
- **Overlap:** a volume and its exposes share their text, so count pages in the denominator with that in mind.

## Running it: tiers, cost, and the baseline

Everything below was measured on 2026-11-03 on this machine: 16 cores, TeX Live 2026, pdfTeX 1.40.29, with other agents compiling Rust at the same time (load average between 7 and 22 through the baseline). `python3 -I tests/corpus/table.py --compare baseline` prints the tables again from what is recorded.

### One line for bring-up

```sh
python3 -I tests/corpus/run.py smoke --engine E
```

The 30 entries of the smoke tier: 9 ladder rungs, 9 of the owner's documents and 12 public ones, or 21 on a checkout without the private manifests. Last pass only, no instrumented pass, no raster, no box log, and a candidate timeout of 8 s (`--timeout-cap`; 60 for a debug build). It prints one line per entry that differs, then `SMOKE X / Y identical`, then the `boxlog` command for the first failure. Exit status 0 only if all are identical.

| Measured | Wall time |
|---|---|
| pdflatex, oracles cached | 5.4 s |
| rstex through its wrapper, oracles cached | 7.9 s |
| pdflatex, from an empty oracle cache | 16.6 s |
| A hang on every entry, by the timeout cap | at most 30 s |

`E` is invoked like pdflatex with `-fmt=pdflatex`, so an engine that cannot read the installed formats needs a wrapper that finds formats built by the same binary: see "How a candidate is invoked".

It is not the gate, and its last line says so. `mutate/matrix.py --profile smoke` shows it misses 14 of 65 realistic bugs: `kern-tfm-1sp`, `glue-1sp`, `hyph-hidden`, `macro-invisible`, `catcode-invisible`, `format-macro-on-ordinary-doc`, `line-number`, `input-lineno`, `log-message-word`, `log-only-warning-dropped`, `stale-aux-first-read`, `stream-length`, `banner-other-string`, `banner-stale-table`.

### Each tier

```sh
R="python3 -I tests/corpus/run.py"
$R prepare -j 8                                      # the oracle, every tier. Cached: later runs re-hash what each document read, and compile only what changed
$R compare --engine E --tier smoke -j 8              # 30 entries, every level
$R compare --engine E --tier standard -j 8           # smoke and standard
$R compare --engine E -j 8                           # everything: this is what "passes the corpus" means
$R compare --engine E --only-failed-last-run -j 8    # after a fix
```

A tier includes the ones below it, and `--tier-exact` selects one alone. `-j` defaults to 4. `compare` prepares any oracle it finds missing, so `prepare` is never required first, only cheaper to do once. A fresh checkout first needs its downloads, from `public/fetch.py` and from `arxiv/sample.py fetch` and `extract`, and the generated documents that go to `target/`, from `gen/all.py`, `gen/extra.py`, and `cd/extract.py` once the rest is prepared.

What it costs, in wall time on this machine under that load:

| Run | Entries | Wall | CPU |
|---|---:|---:|---:|
| `smoke` | 30 | 5 to 8 s | 35 s |
| `compare --tier smoke`, oracles cached | 30 | 21 s | 2 min |
| `compare --tier standard`, from an empty oracle cache, `-j 7` | 1,137 | 32 min | 3.6 h |
| `compare --tier standard` again, `-j 7` | 1,137 | 14 min | 1.6 h |
| `compare`, all tiers, oracles prepared, part of the instrumented fingerprints cached, `-j 8` | 14,308 | 3 h 39 min | 21 h |
| `prepare`, all tiers, with 666 entries to compile and 13,641 to re-hash, `-j 8` | 14,308 | 24 min | |
| `prepare`, all tiers, from nothing | 14,308 | about 2.5 h, estimated | 13.2 h |

The last line is an estimate and not a run: the recorded CPU of two clean compiles of every entry, over the 5.2 cores the first public prepare achieved at `-j 8`. Everything here is pdflatex as the candidate, so a faster engine pays less of the `compare` lines. The oracle's own instrumented pass runs twice, once per entry, and is cached, so on the standard tier a second `compare` cost about 70% of a first one. One extra pass on each side is most of the cost of the default levels: `--bringup` is what to use when that matters, and it says what it gave up.

Per tier on its own:

| Tier, on its own | Entries | Comparable | Substantive | Pages | Oracle CPU to prepare it (two clean compiles of each) | Oracle CPU, one last pass of each |
|---|---:|---:|---:|---:|---:|---:|
| smoke | 30 | 30 | 30 | 198 | 142 s | 34 s |
| standard | 1107 | 1067 | 1036 | 14,090 | 2.0 h | 1,677 s |
| full | 13171 | 12996 | 12302 | 128,586 | 15.6 h | 4.3 h |

Disk: `target/corpus` is 8.7 GB after all this, 3.6 GB of it oracles, and `refs/corpus` is 1.2 GB. Traces come and go in `target/corpus/w`, up to 2 GiB each, and reached 12 GB with several runs in progress.

The other groups stand apart from `compare`:

| Group | Command | Time | Baseline |
|---|---|---|---|
| Bug matrix, three profiles | `python3 -I tests/corpus/mutate/matrix.py --profile defaults --profile bringup --profile smoke -j 4` | 10 min | Defaults 65 / 65, controls 6 / 6 under each. `bringup` and `smoke` miss 14 |
| Runner self-check | `python3 -I tests/corpus/run.py selfcheck -j 4` | 5 to 6 min, 20 to 30 at `-j 6` under load on 2026-11-04 | 178 / 178 |
| Snapshot soundness | `python3 -I tests/corpus/snapshot/run_snapshot.py --check-mutants -j 4` | 70 s | pdflatex 88 / 88, none vacuous. An engine replaying its first run fails 87; a real `mylatexformat` dump fails 58 |
| Diagrams, real PGF on both sides | `python3 -I tests/corpus/cd/compare_native.py geometry --engine /usr/bin/pdflatex -j 7` | 3.5 min | 2,762 / 2,762 of the 3,246 diagrams; the other 484 are in documents the oracle fails on |
| Diagrams, can it fail | `python3 -I tests/corpus/cd/compare_native.py check-negative` | 6 min | 28 diagrams: unchanged passes 28; shifted 0.5 bp fails 28, 0.05 bp fails 28, 0.02 bp fails 26 |
| What counts | `python3 -I tests/corpus/audit.py --blank-check` | 2.5 min | 13,368 of 14,093 substantive, 0 blank PDFs |

### The corpus

`Comparable` is the denominator of `compare`. `Vacuous` and `Duplicates` are inside it, and the `substantive:` line of every summary takes them out; `audit.py` has the rules. Oracle fails and Excluded are outside it, and stay listed with a reason in every report. Tiers count all entries, excluded ones too.

| Source | Entries | smoke | standard | full | Excluded | Oracle fails | Nondet. | Comparable | Vacuous | Duplicates | Substantive | Pages |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `ladder` | 20 | 9 | 11 | 0 | 0 | 0 | 0 | 20 | 0 | 0 | 20 | 565 |
| `user` | 4 | 0 | 4 | 0 | 0 | 0 | 0 | 4 | 0 | 0 | 4 | 95 |
| `local` | 208 | 9 | 188 | 11 | 23 | 10 | 0 | 175 | 0 | 0 | 175 | 8,900 |
| `public-stacks` | 233 | 1 | 22 | 210 | 0 | 0 | 0 | 233 | 0 | 0 | 233 | 22,853 |
| `public-books` | 42 | 1 | 19 | 22 | 0 | 1 | 0 | 41 | 0 | 0 | 41 | 9,426 |
| `public-notes` | 214 | 1 | 66 | 147 | 0 | 4 | 0 | 210 | 0 | 0 | 210 | 7,954 |
| `public-manuals` | 144 | 1 | 53 | 90 | 0 | 13 | 0 | 131 | 0 | 0 | 131 | 5,615 |
| `public-knuth` | 24 | 1 | 6 | 17 | 2 | 0 | 0 | 22 | 0 | 0 | 22 | 2,076 |
| `public-latex2e-docs` | 225 | 1 | 23 | 201 | 0 | 2 | 0 | 223 | 3 | 0 | 220 | 4,665 |
| `public-latex3-docs` | 119 | 1 | 22 | 96 | 0 | 0 | 0 | 119 | 0 | 0 | 119 | 4,656 |
| `public-latex2e-tests` | 1421 | 2 | 268 | 1151 | 0 | 1 | 0 | 1420 | 39 | 4 | 1377 | 1,883 |
| `public-latex3-tests` | 263 | 2 | 60 | 201 | 0 | 0 | 0 | 263 | 1 | 1 | 261 | 20 |
| `public-package-tests` | 140 | 1 | 23 | 116 | 0 | 0 | 0 | 140 | 4 | 1 | 135 | 201 |
| `arxiv` | 400 | 0 | 40 | 360 | 10 | 35 | 0 | 355 | 0 | 0 | 355 | 9,672 |
| `coverage` | 10267 | 0 | 200 | 10067 | 0 | 5 | 0 | 10262 | 44 | 623 | 9595 | 60,081 |
| `coverage-extra` | 95 | 0 | 77 | 18 | 0 | 0 | 0 | 95 | 0 | 5 | 90 | 1,202 |
| `cd` | 477 | 0 | 23 | 454 | 0 | 109 | 0 | 368 | 0 | 0 | 368 | 2,950 |
| `cd-local` | 12 | 0 | 2 | 10 | 0 | 0 | 0 | 12 | 0 | 0 | 12 | 60 |
| **total** | 14308 | 30 | 1107 | 13171 | 35 | 180 | 0 | 14093 | 91 | 634 | 13368 | 142,874 |

These tables are the manifests of 2026-11-04 and the oracles as they stood that day, by `table.py`. The manifests have 14,308 entries, and 14,093 are comparable, more than the baseline below, as `texlive-publishers`, `texlive-fontsextra` and `texlive-pstricks` have been installed since, so that 139 oracle failures in the arXiv sample are now 35.

What the 14,093 comparable entries are: 6,439 load one package, class or language and typeset a line; 2,000 are fuzz cases; 1,823 are regression tests judged on their log; 1,441 test one primitive; 333 test fonts; 95 are `extra/`; 49 are stress tests; 380 are diagram documents; 1,533 are real documents, which is where typesetting at length gets tested. 634 duplicates and 91 vacuous entries are out of the substantive count: 66 stop at load on a missing file, 24 are regression tests with nothing between their markers and no page, 1 is an over-long input line.

### The baseline

The system pdflatex as candidate against itself, in both modes and at every level, with no flag but `-j 8`. An engine that is the oracle has to come out identical, so any other result is a defect of this runner or a document that moves between runs. This is the run of 2026-11-03, over the 13,965 comparable entries there were then, of 14,307, and it is not the table above: its numbers are what was run.

```sh
python3 -I tests/corpus/run.py compare --engine /usr/bin/pdflatex -j 8 --run-id baseline
```

| Source | Last pass | From scratch |
|---|---:|---:|
| `ladder` | 20 / 20 | 20 / 20 |
| `user` | 4 / 4 | 4 / 4 |
| `local` | 175 / 175 | 175 / 175 |
| `public-stacks` | 233 / 233 | 233 / 233 |
| `public-books` | 41 / 41 | 41 / 41 |
| `public-notes` | 209 / 209 | 209 / 209 |
| `public-manuals` | 124 / 124 | 124 / 124 |
| `public-knuth` | 22 / 22 | 22 / 22 |
| `public-latex2e-docs` | 223 / 223 | 223 / 223 |
| `public-latex3-docs` | 117 / 117 | 117 / 117 |
| `public-latex2e-tests` | 1420 / 1420 | 1420 / 1420 |
| `public-latex3-tests` | 263 / 263 | 263 / 263 |
| `public-package-tests` | 140 / 140 | 140 / 140 |
| `arxiv` | 251 / 251 | 251 / 251 |
| `coverage` | 10262 / 10262 | 10262 / 10262 |
| `coverage-extra` | 95 / 95 | 95 / 95 |
| `cd` | 354 / 354 | 354 / 354 |
| `cd-local` | 12 / 12 | 12 / 12 |
| **total** | **13965 / 13965** | **13965 / 13965** |

**13,965 / 13,965 comparable entries identical, in each mode. Substantive: 13,145 / 13,145.** Oracle fails 307, excluded 35, nondeterministic 0, harness errors 0, skipped 0.

That is three runs, and all three are recorded under `target/corpus/runs/`. `baseline` gave 13,954 / 13,965 in each mode. The other 11 entries, all with warnings naming the program, were false differences of this runner: plain entries run the oracle as `/usr/bin/pdftex` and this candidate as `/usr/bin/pdflatex`, so the warnings wrap at other columns, and the normal form got one that ends at column 79 wrong. Fixed, with a self-check over names of 32 lengths. `baseline-retry` runs those 11 and gives 11 / 11 in each mode. `baseline-messages` runs all 243 entries whose log has such a message under the final normal form, and gives 240 / 240 in each mode, with 3 oracle-fails. The other entries were not run again after that fix, which touches only those lines. `python3 -I tests/corpus/table.py --compare baseline --extra-compare baseline-retry --extra-compare baseline-messages` prints the table.

What the identical verdicts rest on:

| Level, last-pass results | Equal | Not judged |
pdflatex against itself cannot show a false difference that needs another engine name or banner. So rstex's M4 build also went through the standard tier, last pass, no raster (`target/corpus/verify/runs/rstex-standard*`), and that found three more in this runner, all fixed: a qpdf complaint on an included PDF held against the candidate at L6, the banner key with an underscore, and the banner inside an object stream. What is left there is 1,065 / 1,094, and the 29 are the engine's or its wrapper's: `, glue set 0.0` in box dumps, `changing` for `reassigning` at 2^31 - 1, a 32768 pt limit, and `-fmt=latex`, which the wrapper does not map. Since then the box dumps agree and the wrapper maps it, and of those only the two at 2^31 are left, on the accepted list.

|---|---:|---|
| L0, the log, exit status; L4, L5 and L7 where there is a PDF | every comparable entry | |
| L2 box logs | 13,933 | 13 where the oracle's trace moves |
| L1 assignments and restores | 13,142 | 791 over `--l1-max-ms`, 13 where the oracle's trace moves |
| L6 uncompressed bytes | 11,826 | The rest have no PDF |

From scratch ran as its own passes on 2,704 entries of more than one pass. On the other 11,567 the oracle needs one pass, so it is the same run as the last pass and is not run twice. 1,076 entries are judged on how the oracle fails, and 12,884 of the 13,368 batch units are in comparable entries; the other 484 are the diagrams in documents the oracle fails on. A fresh run of the standard tier from an empty oracle cache agreed with all of this: 1,094 / 1,094 in each mode.

### What moves between runs

The oracle's two clean runs classify 0 entries as nondeterministic. What moves is smaller than that, and it is stated here because a candidate gets no credit for it:

| Entries | What | Which |
|---:|---|---|
| 356 | The manifest pins the seed with `\pdfsetrandomseed 42`, because tagpdf draws UUIDs from the clock-seeded generator. Comparable only because of that | The tagged-PDF regression tests, first `l3build/latex2e/base--testfiles-search/tlb-metadata-000` |
| 13 | The trace moves between clean runs and the page does not, so L1 and L2 do not judge them: a random seed nothing prints, or a time | `coverage/pkg/axessibility`, `latex-lab-testphase-latest`, `practicalreports`, `tagpdf`, `tikzducks`, `tikzlings`, `tikzlings-cats`, `tikzlings-marmots`, `tikzmarmots`, `tikzmarmots-v1`; `l3build/latex2e/base--testfiles-lthooks/github-1078`; `l3build/latex3/l3kernel--testfiles/m3benchmark001`, `m3benchmark002` |
| 1 | The log moves, so it does not gate: `\pdffilemoddate` of a restored file | `docs/latex2e/required--graphics/grfguide.tex` |
| 1 | The whole log moves and its l3build form does not, so only the form gates: it prints elapsed time | `l3build/latex2e/base--testfiles-lthooks/github-1078` |

None of the owner's documents is among them. `prepare` runs each entry twice and compares, and the baseline ran each again in both modes, so a document that moves only rarely could still be here unseen.

### What this does not establish

- **Survivorship in the arXiv sample.** 35 of 390 papers are `oracle-fails`, down from 139 with `texlive-publishers`, `texlive-fontsextra` and `texlive-pstricks` installed.
- **The oracle's output only.** All of this measures what a run wrote. Building rstex with `-C instrument-coverage` and mapping the regions never run back to WEB sections has not been done; see "Line coverage" above.
- **Terminal output, other interaction modes, shell escape** outside `snapshot/taint`. See Bounds.
