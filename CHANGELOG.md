# Changelog

All notable changes to Loom. Format loosely follows Keep a Changelog; this
project versions by iteration, not semver.

## 2026-12 — Idle sidebar, prompt-cache signal, escalation workspace

- The TUI's idle sidebar shows the real task budgets, writes choice, and
  command policy instead of fixed samples. Shell reads `sandboxed` under
  the default policy, which never asked.
- In the TUI `edit_file`, `replace_all`, `replace_symbol`, `lsp_rename`,
  and `lsp_format` ask for approval like `write_file`, and the same `a`
  answer and saved choice cover them all. The prompt shows the lines the
  edit removes and adds, and the files it creates, moves, or deletes.
  Declining one file of an `edit_file` batch writes none of it;
  `replace_all` asks once for the whole sweep; `replace_symbol` asks
  before each change. An edit is refused if its file changed while the
  prompt was open. `/tools` now lists `replace_all`.
  Waiting for an answer no longer times out after 120 s but after 600 s,
  and a prompt closes when its call is gone.
- Language-server edits refuse `.git`, `.loom`, and `.cargo` at the
  workspace root, like every other edit tool.
- Event schema v24: `ContextProgress.prefix_stable` reports whether a
  request extends the previous one unchanged. The sidebar's cache line
  used to infer this from token counts and missed rewritten history.
- `--stall-escalation-workspace` (`LOOM_STALL_ESCALATION_WORKSPACE`):
  `continue` (default), `session-start`, or `before-last-edit`.

## 2026-11 — MCP: post-job unload meta-tool

- `feat(mcp)`: `mcp_unload_tools` completes the deferral trio — search,
  load, and now explicit unload. A job that finishes drops its MCP tool
  schemas from the session surface immediately instead of waiting out
  `mcp_idle_evict_turns` (default 8) idle turns. `ToolSurface::evict`
  (loom-kernel) removes names from loaded, queued, and usage stamps in
  one mutex pass, fail-closed on names not on the surface; unloaded
  tools re-load on demand. The kernel loop now retires every loaded
  tool at the start of each new task (`ToolSurface::retire_all`,
  honoring the `evict_after_idle_turns = 0` never-evict pin) — skills
  symmetry: a finished job's schemas never ride a fresh task's
  compiles, and weaker models that forget `mcp_unload_tools` leak at
  most one task. Idle eviction remains the in-task safety net.

- the `/tools` TUI screen now shows the surface: a deferred-catalog
  count line, a "LOADED ON THE SURFACE" block (live pull via
  `Engine::mcp_loaded_tools`/`mcp_deferred_count`, capped at 8 names
  plus overflow), and a loaded count in the footer — hidden until a
  session attaches. Meta-tool calls still render as ordinary tool
  calls, and `r` still reloads the manifest without respawning:
  mid-session re-attach remains an engine reopen by design (spawn,
  trust, and lockfile pinning all happen at open).
  meta-tools appear only when a catalog exists (`always_load`-only
  servers still see none), the load description and facts menu now
  mention unload, and the frozen default is untouched.



- `feat(pruning)`: skill bodies are task-scoped — loaded once per task,
  then retired to a one-line stub at the next task's brief (in-task
  duplicate loads retire the same way; the live body survives). A new
  `RetiredSkill` stub reason marks them; operator pins still win. Task
  end is detected in the compiler via the live brief (last user item)
  moving past the frozen checkpoint's `brief_index`, firing a new
  `TaskBoundary` arm below the window trigger — at most one cache miss
  per task, and byte-stable between boundaries.
- `feat(skills)`: skills are on by default in the CLI and TUI (the
  model-driven half of dual invocation: facts menu + `load_skill`
  without passing a flag); `--skills` is a kept no-op, and the bare /
  eval arm still strips them so the frozen protocol is byte-identical.
- `feat(skills)`: skills load primarily from the personal skills
  directory (`$LOOM_CONFIG_DIR`/`$XDG_CONFIG_HOME`/`~/.config` under
  `loom/skills/`), falling back to the workspace's neutral
  `.agents/skills/`; a same-name personal skill wins. The engine stays
  environment-free (ADR-008): frontends pass the path via
  `EngineConfig::native_skills_dir`, so the frozen eval suite is
  unaffected.
- `feat(tui)`: `/skill NAME [prompt]` — the explicit half of the skills
  seam. It submits a task that tells the model to call `load_skill`
  first, so the load rides the normal tool path (budgets, telemetry,
  confinement). Bare `/skill` shows usage plus the on-disk menu;
  `/skill` without `--skills` says so.

## 2026-11 — LSP client fixes and coverage

- `fix(lsp)`: language servers now inherit `HOME`, `CARGO_HOME`,
  `RUSTUP_HOME` and `TMPDIR` alongside `PATH`. Rustup shims previously
  aborted with "failed to determine cargo home", leaving `--lsp` silently
  server-less; gopls also gets a writable Go build cache.
- `fix(lsp)`: advertise `textDocument.publishDiagnostics`, so push-only
  servers (typescript-language-server, pyright) actually publish into the
  diagnostics cache.
- `feat(lsp)`: manifest-only servers can own file suffixes
  (`suffixes = [".foo"]`); `content modified` responses are retried, and
  empty read answers are retried for 3 s during the first 10 s after
  attach. An attach with no servers now leaves a menu note instead of
  staying silent.
- `feat(lsp)`: table entries with no canonical marker now auto-attach when
  a file with one of their suffixes exists (bounded scan), so the shell
  servers stop being unreachable; `.bashrc` is a bash suffix and zsh is
  covered by `shell-lsp` (`.zsh`, `.zshrc`).
- `test(lsp)`: ignored live smoke tests for Rust, Go, C, TypeScript and
  Python in `crates/loom-tools/tests/lsp_live.rs`.

## 2026-11 — dependency maintenance

- `deps`: update direct dependencies to current stable releases: `schemars`
  1.2.3, `sha2` 0.11.1, `nix` 0.31.3, and `toml` 1.2.1. Adapt SHA-256
  hex rendering and schema normalization for the updated APIs and JSON
  Schema 2020-12 output.
- `deps`: replace the Linux zbus Secret Service adapter with the maintained
  D-Bus adapter, removing the three unmaintained `zbus_names`/`zvariant`
  advisories while retaining the keyutils fallback.
- `chore`: remove unused `tracing` dependencies and refresh the lockfile.
  `cargo audit` reports no advisories; remaining `cargo outdated` entries
  are lockfile candidates without resolved dependency paths.

## 2026-11 — Adversarial review round 2: CI and residual cleanup, part 3

- `ci`: workflow permissions now default to read-only repository contents;
  cargo-deny checks dependency advisories, license policy, bans, and
  source policy alongside cargo-audit. Internal workspace path crates
  carry their matching `0.1.0` version requirements, allowing wildcard
  dependency requirements to remain denied. Unmaintained-crate findings
  remain informational unless introduced again; vulnerability advisories
  are blocked by the dedicated audit job.
- `test(providers)`: raw TCP stall/cancellation fixtures now consume the
  complete HTTP request before responding, avoiding a race where an early
  response reset reqwest while it was still sending the JSON body.
- `docs`: README now says macOS and Linux are the supported host
  platforms; Windows support is explicitly not available yet.

## 2026-11 — Adversarial review round 2: residual cleanup, part 2 (S5/S6/S7/F-03)

- `fix(engine)`: the auth database connection now waits up to five
  seconds on SQLite writer contention (review S5), matching the
  session store rather than surfacing a spurious immediate
  `SQLITE_BUSY`.
- `fix(store)`: the full schema migration chain and version upsert now
  share one transaction (review S6); a crash cannot leave newer table
  shapes recorded under an older schema version.
- `fix(store)`: when an event envelope fails to deserialize, the
  loader checks its recorded `schema_version` first (review S7). A
  future schema now reports “session written by a newer loom” with
  both versions; malformed same/older-schema data still reports
  corruption.
- `fix(engine,cli)`: host git now probes repository-local
  `filter.*` entries and passes per-filter identity clean/smudge
  overrides, disables filter processes, and clears `required`
  (residual F-03). Repo-configured filters can no longer execute
  during `git add`, worktree checkout, or rewind. Global operator
  configuration remains honored; a planted-filter regression test
  asserts both that the probe never runs and the staged blob is
  unchanged.

## 2026-11 — Adversarial review round 2: residual cleanup, part 1 (F-09/E3/E4)

- `fix(tools)`: the deny list is argv-aware (review F-09, High). It
  matched argv[0] only, so with `[[deny]] program = "curl"` the
  reproductions `sh -c "curl --version"`, `env curl --version`, and
  `xargs -n1 curl --version` all ran. Every verdict gate
  (`run_command`, `run_background`'s shared `prepare_exec`,
  fast-path, fused verify) now consults `verdict_for_argv`: for the
  known exec-wrapper set (sh/bash/zsh/dash/ksh, env, nice, nohup,
  timeout, xargs, sudo, watch, find) the arguments are scanned —
  direct tokens for wrapper-style invocation, split words of a shell
  `-c` payload — and a denied name refuses the call, naming the
  wrapped program in the error. Non-wrappers keep argv[0]-only
  semantics (`grep curl file` still runs); obfuscated payloads remain
  out of scope for a name-scan — the sandbox is the boundary, the
  deny list shapes UX.
- `fix(tools)`: bounded reads replace stat-then-read in
  `edit_file` and both symbol-tool load paths (review E3) — a file
  growing between `metadata` and `read` used to load unbounded; the
  limit is now enforced on what was actually read through a `take()`
  handle.
- `fix(tools)`: atomic-write temp files are no longer predictable or
  followable (review E4): the name mixes pid + counter + nanoseconds,
  and the handle is created with `create_new` (O_EXCL) — a planted
  symlink at a guessed temp name can never be written through;
  collisions retry under a fresher name. Test carpet-bombs 192
  symlink names and asserts the target file still lands while the
  linked host file stays untouched.

## 2026-11 — Adversarial review round 2: eval integrity + doc drift (PR12)

- `fix(eval)`: SWE-bench runs can no longer mine the fix locally or
  fetch it silently (review F-05). The container script destroys the
  testbed's git history before the agent starts (refs except HEAD
  deleted, reflogs expired, unreachable objects pruned — the scorer
  compares patches, so a refless worktree scores identically; the
  multilingual Rust script carries the same tail, hash re-pinned).
  After each run, `swebench-run` scans the trajectory for
  `git fetch/clone/pull`, `github.com` URLs, and `pip
  install/download`, writes per-run `integrity_flags`, prints them,
  and totals `integrity_flagged_runs` in the sweep report; docs/eval.md
  adds the matching honesty rule (a flagged run is not a clean solve).
  In 105 audited pre-guard runs no trajectory hit any of these routes —
  the guards make that a property, not an observation.
- `docs`: README badge drift fixed (Tests 1268 → 1408, actually counted;
  the 90/100 badge now says "frozen subset"), the measured-90/100
  paragraph now carries the two caveats the badge cannot (the sweep
  spanned two engine builds — pre-dating the one-headline-one-binary
  rule — and its sweep JSON/predictions were never published, so the
  number is a historical baseline, not a head claim; review F-06
  code-side half; full remediation needs a re-run with published
  artifacts). architecture.md's event-schema paragraph caught up with
  the code: schema_version 8 → 15 with the version history summarized
  and its source of truth pointed at `EVENT_SCHEMA_VERSION` (review
  F-14).

## 2026-11 — Adversarial review round 2: event persistence diet (PR11)

- `fix(kernel)`: per-token events no longer hit the events table
  (review S4). `TextDelta` and `ReasoningDelta` forward to live
  consumers exactly as before, but `PersistingEventSink` skips both
  the numbering and the synchronous INSERT for them — they were ~65%
  of all stored rows (36,982 of ~57k in the review's local runs),
  one blocking SQLite write per provider chunk on a tokio worker.
  `ModelCompleted` and the transcript already hold the same content
  durably, and stored sequences stay contiguous from zero. Existing
  sessions' historical delta rows are unaffected; future runs write
  roughly a third of the rows.

## 2026-11 — Adversarial review round 2: policy semantics (PR10)

- `fix(tools)`: the shipped `cargo` rule is deniable (review F-10).
  `[[deny]] program = "cargo"` in `.loom/commands.toml` now drops the
  shipped rule instead of erroring, so a strict workspace can lock
  the build driver out entirely — `build.rs` and proc-macros execute
  arbitrary code even inside the sandbox. Re-ruling `cargo` after
  denying it remains a manifest error.
- `fix(tools,acp)`: operator approvals show the full command line
  (review F-13). The ask resolver now receives
  `AskRequest { program, args, sandboxed, network }`, and the ACP
  permission title renders the argv (arguments containing whitespace
  or quotes are quoted), so `sh` can no longer hide `-c 'curl … |
  sh'` behind a one-word `Run `sh`` approval. `verify` consults the
  same resolver for `ask` verdicts instead of failing closed on
  every driver approval.

## 2026-11 — Adversarial review round 2: provider wire hardening (PR9)

- `fix(providers)`: `Retry-After` in HTTP-date form
  (`Sun, 06 Nov 1994 08:49:37 GMT`) is now honored, not just
  delay-seconds; a date already in the past means "retry now"
  (review P1).
- `fix(providers)`: the Anthropic adapter tolerates a trailing slash
  in its base URL, same as every OpenAI-wire adapter —
  `https://host/` no longer produces `//v1/messages` (review P2).
- `fix(providers)`: a stream that sends the same tool-call id on two
  distinct calls now fails with a `Protocol` error naming the id
  instead of dispatching ambiguous duplicates (review P3).
- `fix(providers)`: an unknown mid-stream 4xx is classified
  `InvalidRequest` — permanent — instead of falling into the
  retryable `Server` catch-all that re-sent the same rejected
  request (review P4; retrying after provisional deltas remains
  by design: `ModelRetry` marks the discard point).
- `fix(providers)`: every base-URL entry point (the six
  `with_base_url` builders plus `CustomConfig::new`) warns when the
  URL is plain `http://` to a non-local host: the API key and the
  conversation travel unencrypted. Loopback, link-local, and
  `.local`/`.internal` gateways stay quiet (review P5).
- `fix(providers)`: the Anthropic stream stops ingesting at
  `message_stop`; trailing events in the same batch (keepalives,
  junk from a proxy) no longer land in the response (review P6).

## 2026-11 — Adversarial review round 2: session single-writer lease (PR8)

- `fix(kernel,store,engine)`: the session lease (ADR-008) is no longer
  dead code (review S3). The lease columns and `acquire/renew/release`
  existed, but nothing acquired one — two loom processes could drive
  the same session and interleave transcript writes. The task loop now
  acquires the lease before a run's first persist (renewed every turn,
  released by a drop guard on every exit path; in-memory stores get
  trivial grants through new `SessionStore` trait defaults), and a
  second writer fails fast with `TaskError::SessionLeased` naming the
  holder. A crashed writer blocks resumption for at most the 5-minute
  TTL.

## 2026-11 — Adversarial review round 2: rewind + artifact integrity (PR7)

- `fix(cli)`: a tier-2 boundary restore no longer writes through
  symlinks (review S1). A sandboxed model can plant
  `ln -s ~/.ssh/authorized_keys victim.txt` inside the workspace and
  let the next rewind "restore" a pre-image straight out of it;
  planning now refuses any entry whose path passes through a symlink
  (intermediate directories included), apply re-checks each entry in
  the fork window, and the restore write itself is a same-directory
  temp-file + rename, which replaces a link instead of following it.
- `fix(kernel,store)`: artifact reads now verify the body still
  hashes to its recorded sha256 (review S2 — the sha column was
  metadata a restore trusted blindly). Both the SQLite and memory
  stores re-hash on `get`/`find_by_sha256` and return
  `StoreError::Corrupt` on drift (bit rot, a hand-edited blob, a
  foreign store), so a drifted pre-image refuses instead of landing
  in a file.

## 2026-11 — Adversarial review round 2: batch-edit spans + path overlap (PR6)

- `fix(tools)`: a batch edit whose `old_string` swallowed an earlier
  edit's replacement no longer panics *after* the file is written
  (review E1). `replace_span` now drops recorded echo spans that
  intersect the replacement range — their bytes are gone — instead of
  shifting them to stale, sometimes mid-UTF-8 offsets that the echo
  renderer byte-slices through. The engine no longer crashes on a
  legal (if unusual) model batch, and the echo shows one honest
  region for the swallowing edit.
- `fix(kernel)`: path-overlap checks now compare normalized
  spellings (review E2): `./a`, `a//`, and `a` are the same file, so
  touches that spell one path differently no longer escape V13
  scheduling mutual-exclusion or leave stale V14 cache entries
  behind their own writes. Shared by the scheduler, the tool cache,
  and context pruning.

## 2026-11 — Adversarial review round 2: dependency advisories + CI audit (PR5)

- `chore(deps)`: cleared all eight RustSec advisories the review found
  in `Cargo.lock` (F-07): rustls 0.23.45 → 0.23.46 (RUSTSEC-2026-0346
  through -0349: Debug-printed session secrets, ECH rejection data
  leak, pre-auth Brotli decompression bomb, ServerHello key-exchange
  downgrade), rustls-webpki 0.103.15 → 0.103.16 (-0382: distrusted
  intermediates accepted), webpki-root-certs 1.0.9 → 1.0.11 (-0383:
  distrusted emSign intermediates trusted), ctutils 0.4.3 → 0.4.8
  (-0385: non-constant-time mask generation), and libsqlite3-sys
  0.38.2 → 0.39.1 (-0459: bundled C SQLite CVE-2026-119375), which
  required rusqlite 0.40.2 → 0.41.1. tokio 1.53.1 → 1.54.1 and
  async-executor 1.14.0 → 1.14.1 clear an unsound `AsyncFd` advisory
  and a yanked release. Full workspace suite green on the new graph
  (51/51); `cargo audit` now reports zero vulnerabilities, with the
  unmaintained Linux keyring adapter dependency remaining as a visible
  warning.
- `ci`: new `cargo audit` job runs on every push and PR, so a stale
  lockfile or an advisory published against a pinned version fails the
  build instead of shipping (review §6: no audit step existed).

## 2026-11 — Adversarial review round 2: manifest trust gate (PR4)

- `feat(tools,cli)`: workspace manifests now load through an operator
  trust store (review F-02/F-12 — the *shipped* malicious manifest,
  the case PR1's write gate could not cover). `.loom/commands.toml`,
  `.loom/verify.toml`, and `.loom/mcp.toml` are honored in full only
  when their SHA-256 is pinned in `~/.config/loom/trust.toml` (path
  outside every workspace; `LOOM_TRUST_FILE` overrides for tests and
  harnesses). Unpinned or edited-since-pinning: the command policy
  keeps its program allowlist, limits, and deny list but loads with
  every escalation field stripped (`sandbox = false`, `network =
  true`, `extra_writable`, `env_allow`); the verify runner refuses to
  run (it executes unsandboxed on the host); MCP manifests attach no
  servers. New `loom trust` subcommand reviews and pins (or
  `--status`); the store is per-workspace-path, digest-keyed, written
  atomically under a mutex. A `.loom/mcp.toml` allowlist remains an
  explicit operator opt-in — the gate just checks the operator
  actually saw the bytes.

## 2026-11 — Adversarial review round 2: sandbox LaunchServices seal, home secrets, canonical grants (PR3)

- `fix(tools)`: the Seatbelt profile now carries a blanket
  `(deny mach-lookup)`, sealing the LaunchServices escape found in
  review (F-08: `open -g -j ./P.app` started a bundle *outside* the
  sandbox through `(allow default)`; named per-service mach denies do
  not enforce on current macOS). Exec denies of
  `/usr/bin/open|automator|shortcuts` add friction against the same
  front door. Verified empirically that toolchains are unaffected:
  git, cargo (full build), python, and DNS/HTTP under a network
  grant all run under the blanket deny. Regression test launches a
  real app bundle under the profile and asserts both that `open`
  fails and that the bundle never ran.
- `fix(tools)`: home credential material is now denied *read* inside
  the sandbox (review F-11): `~/.ssh`, `~/.gnupg`, `~/.aws`,
  `~/.kube`, `~/.netrc`, `~/.git-credentials`, loom's own database
  and config (`~/.local/share/loom`, `~/.config/loom`, plus the
  `LOOM_DATA_DIR`/`LOOM_DB`/`LOOM_CONFIG_DIR` overrides), and on
  macOS the on-disk keychain stores (`~/Library/Keychains`,
  `~/Library/Security`; the daemon's IPC is sealed by the mach
  deny). bwrap parity via empty `--tmpfs` shadows. An operator's
  `extra_writable` grant covering a secret remains the single,
  explicit escalation axis (e.g. admitting sandboxed `ssh`).
- `fix(tools)`: every writable sandbox entry — workspace, temp, cargo
  home, `CARGO_TARGET_DIR`, and manifest `extra_writable` grants — is
  canonicalized as far as it exists before entering the profile or
  bind list (review F-01). A grant spelled through a symlink
  (`/tmp/…` on macOS resolving to `/private/tmp/…`) now matches the
  child's real syscalls; before, every write fell through to the
  blanket deny (the cause of all eight sandbox test failures in the
  review's symlinked-`CARGO_TARGET_DIR` run).

## 2026-11 — Adversarial review round 2: host-git hardening (PR2)

- `fix(engine,cli)`: every git invocation loom itself runs on the host —
  the facts scan (`repo.rs`), worktree machinery (`worktrees.rs`), and
  the CLI rewind checkpoint (`cli/workspace.rs`) — now passes
  `-c core.quotepath=false -c core.fsmonitor=false -c
  core.hooksPath=/dev/null` and `GIT_CONFIG_NOSYSTEM=1` (new
  `engine::hostgit` module). A `.git/config` naming programs for git to
  execute (fsmonitor spawns on every status; `core.hooksPath` fires on
  `reset --hard` during rewind) no longer runs them under loom's own
  credentials (review F-03). The rewind snapshot diff passes
  `--no-ext-diff --no-textconv` so repo-config diff drivers cannot
  execute either. Residual: `filter.*` commands on content-rewriting
  operations (`git add -A`, worktree checkout) have no blanket `-c`;
  the shipped-manifest trust gate owns that class.
- Regression coverage: `git_state_ignores_a_planted_fsmonitor` and
  `git_invocations_ignore_a_planted_hooks_path` pin the knobs with real
  probe scripts.

## 2026-11 — Adversarial review round 2: workspace control-state protection (PR1)

- `fix(tools)`: `write_file`, `edit_file`, and `replace_symbol` now refuse
  workspace control state — `.loom/`, `.git/`, and `.cargo/` at the
  workspace root (case-folded; nested `sub/.git` is ordinary content;
  reads unaffected). A model-written `.loom/verify.toml` runner or
  `.loom/commands.toml` escalation was unsandboxed host execution
  (review F-02/F-12), and `.git/hooks`/`config` planted from inside the
  sandbox were executed by host-side git (F-03).
- `fix(tools)`: the sandbox holds control state read-only even though the
  workspace is writable — Seatbelt re-denies `.loom`, `.cargo`, and
  git's `config`/`config.lock`/`hooks`/`modules` after the workspace
  allow (later filters win; `subpath` matches case variants because it
  sees the vnode's on-disk name, verified empirically), and bwrap binds
  them `--ro-bind-try` after every writable bind. The git index and
  object database stay writable, so `git status`/`add`/`commit` keep
  working inside the sandbox; an operator's `extra_writable` grant
  overrides the defaults.
- Regression coverage: the review's escape reproduction is pinned as
  `seatbelt_blocks_control_state_writes_but_not_git` (real
  sandbox-exec: `.loom/verify.toml`, `.git/hooks/pre-commit`, and
  `.git/config` writes fail; `git status`/`git add` succeed), plus
  profile/argv ordering tests and the `ensure_mutable` gate tests.
  Residual, tracked for the next PR: a repo *shipped* with a malicious
  manifest or `.git/config` still loads as-is (trust gate pending).

## 2026-11 — Context compiler hot-path reductions (item 3.2)

- `perf(kernel)`: the pruning gate now computes reclaim totals without
  allocating per-call attribution on rejected candidates; the accepted
  path builds the report once from the same walk. Frozen reclaim totals
  are cached by checkpoint across turns.
- `perf(kernel)`: pruning facts borrow tool-call arguments and share
  per-call metadata across results; projected-call membership uses a set.
  Canonical JSON writes into one shared buffer, and context census reuses
  per-message/tool serialization for attribution and aggregate payloads.
- Regression checks pin gate/report reclaim parity and byte-identical
  request-array serialization. Recorded replay remained byte-identical:
  2 turns, 4,859 input tokens, 0 reclaimed, 0 freezes, prefix stability
  1.0000 before and after. This old schema-3 trace cannot validate current
  pruning-event semantics; it shows no token/cache delta and is not a
  wall-clock benchmark.

## 2026-11 — Review fixes round 1: crash, hang and accounting fixes

- `fix(kernel)`: malformed tool-argument excerpts no longer panic on
  multi-byte UTF-8 at the 400-byte cut — the excerpt backs off to a
  char boundary (shared `head_bytes` helper with `event.rs::text_head`).
- `fix(acp)`: one `session/cancel` no longer poisons the session —
  each `session/prompt` gets a fresh `TaskControl`.
- `fix(cli)`: Ctrl-C is now handled during `--best-of` rollouts (first
  press cancels and cleans up worktrees, second exits 130); a
  cancelled rollout exits 130 like the single-run path.
- `fix(providers)`: Anthropic input tokens now count cache reads and
  writes (full-prompt semantics, matching OpenAI `prompt_tokens`).
- `fix(providers)`: an Anthropic stream of only `ping` events now
  trips the content-stall window instead of hanging forever.
- `fix(providers)`: an unknown `finish_reason` classifies structurally
  (ToolCalls/EndTurn) instead of killing the run with a Protocol error.
- `fix`: bounded waits everywhere — `Method::Command` credentials are
  killed after 30 s, ACP permission dialogs deny after 120 s
  (configurable, fails closed), Ctrl-D in `loom chat` cancels a
  running task, and Ctrl-C while idle leaves cleanly with exit 130.
- `fix(tools)`: credential-shaped environment variables are scrubbed
  from spawned children by pattern (`_API_KEY`, `_TOKEN`, `_SECRET`,
  `_PASSWORD`), with a per-program `env_allow` opt-in in
  `.loom/commands.toml`; the kill-on-drop process-group guard can no
  longer arm `killpg(-1)`.
- `fix(tools)`: filesystem tools re-verify path confinement at use
  time (TOCTOU minimum) and write atomically (temp + fsync + rename)
  — a crash mid-write now leaves the previous file instead of a
  truncated one.
- `fix(tools)`: the MCP lock pins the server binary and arguments —
  a changed argv quarantines the server's tools like a changed tool
  definition, and `npx -y`/`uvx` without a version pin warn at
  attach time.
- `fix(tools,engine)`: fused verify (`write_file`/`edit_file` with
  `verify:`) now consults the workspace command policy — an explicit
  deny (or an `unknown = "ask"` posture) skips verification with a
  policy note instead of silently auto-allowing; the standalone
  `verify` tool likewise refuses on an operator deny.
- `fix(engine,cli)`: credential edges — an environment-method account
  with an empty-but-set variable no longer mints an empty secret
  (previously sent as `Authorization: Bearer `); best-of worktree
  dirs and `loom rewind` snapshots are added to the repository's
  local `.git/info/exclude`, so a blanket `git add -A` (model or
  operator) can no longer stage session state or broken gitlinks —
  the tracked `.gitignore` is never touched and manifests stay
  shareable.
- `fix(tools)`: `edit_file` matches LF-only `old_string`s against CRLF
  (and BOM-prefixed) files through a normalized view with an offset
  map — the file's own endings and BOM are preserved, mixed endings
  are never rewritten, and a missing trailing newline stays missing.
- `fix(tools)`: the macOS Seatbelt profile denies Apple-event IPC
  (`appleevent-send` plus an exec deny of `osascript`, which the
  classic filter no longer stops on current macOS) and re-allows
  `/dev/null`, which the blanket write-deny made every sandboxed
  `git` invocation fail on.

## 2026-11 — ACP tails: session/load and operator-gated client MCP (roadmap item 37)

`loom-acp` now serves `session/load` (advertised as
`load_session: true`): the ACP session id *is* the kernel session id
in string form (UUIDv7), and loading rehydrates the durable transcript
from the shared database, so the same id resumes across connections
and process restarts. Unknown or non-v7 ids answer `invalid_request`.
The client's forwarded `mcp_servers` attach only under the new
`--allow-client-mcp` operator gate (default off — ignored with one
warning, byte-for-byte the old behavior): stdio servers only, every
tool loaded eagerly (the editor is the tool picker), ephemeral
in-memory pins with no `.loom/mcp.lock` writes, same sandbox and
hygiene pipeline as manifest servers (`attach_forwarded` shares
`attach_declared`); http/sse is a hard `session/new` error.
Engine-level: `session/new` opens through the async catalog path like
`loom run`; that surfaced a latent `!Send` in `resolve_catalog`'s
future (an auth-store handle alive across the fetch await) — the
catalog loaders now scope the handle so embedders can spawn engine
opens. Design: `docs/acp-tails-design.md`.

## 2026-11 — Server-side context editing hint (roadmap item 12, Anthropic slice, default-off)

`ModelRequest` carries an optional provider-agnostic
`ContextEditingHint` (trigger tokens, keep-N tool uses,
clear-at-least, exclude list); `EngineConfig::context_editing` opts a
frontend in (no CLI/eval surface sets it). The Anthropic adapter
translates the hint into the Messages API `context_management`
`clear_tool_uses_20250919` edit — every knob explicit — and attaches
the `context-management-2025-06-27` beta header only when the edit
rides the body. Serialized requests are byte-identical while the hint
is off (`skip_serializing_if`), so the frozen eval protocol and every
existing config are unchanged. Kernel projection, census, and
compaction stay the only context authority; adapters that cannot
honor the hint ignore it. Verified by wiremock tests both on and off.

## 2026-11 — Weak-suite flags in sweep provenance (roadmap item 1 offline remainder)

`swebench-run --suite-audit <path>` embeds a suite audit's weak-suite
flags in the sweep report's `provenance.suite_audit`: the artifact's
sha256, method version, and dataset sha256, the whole-dataset weak
count, and per-instance flags intersected with the sweep's own
instances — labeled `unconfirmed: true` (the docker mutant re-grade
that would confirm them stays spend-gated). The runner refuses an
artifact whose dataset digest differs from the cached dataset it
runs, and warns when the audit's weak set misses the sweep entirely.
Without the flag, sweep provenance is byte-identical to before.

## 2026-11 — Fast-path rename decline reasons split (roadmap item 34 precondition)

`FastPathDeclined`'s rename reason was one coarse string; now every
guard that declines a mechanical rename names itself
(`intent-rename-collision`, `intent-rename-zero-occurrences`,
`intent-rename-too-many-occurrences`, `intent-rename-verify-failed`,
`intent-rename-write-failed`; event schema 14 → 15, additive — the
field stays a free string, older payloads unaffected). This is item
34's recorded precondition: the LSP-rename fallback's revisit trigger
(a rename ask declined on the target-name guard) is measurable from
recorded events with one grep. The fallback itself stays deferred
until that trigger fires. Design:
`docs/fastpath-decline-reasons-design.md`.

## 2026-11 — Repro-test tie-breaker: evidence-based deferral (roadmap item 39)

Measured before building, deferred on the kill criterion: the tie
population a repro-test tie-breaker would settle does not exist on
any readable surface. Every artifact type that could carry
candidate-level scores was enumerated — selfopt ledgers and reports
(none exist on disk, in the data directory, or anywhere in git
history; the artifact that would contain ties has never been
produced), suite-audit v3 (patches and structural counts; scoring
delegated to the external harness), swebench sweeps (binary
resolved/unresolved, one candidate per run). Ties observed: zero.
The remedy is also spend-gated (a repro re-run is paid probe
traffic; offline replay cannot mint new outcomes), and re-run
gating already ships at the right layer (kernel autofix keeps a fix
only when a re-run improves diagnostics; `probe_failures` already
counts non-reproducing runs inside a probe). Revisit trigger
recorded in roadmap item 39: the first selfopt ledger with a
selection where two adopted candidates tie on
`(input_improvement_pct, probe_failures)` — the ledger's `Decision`
rows already carry both fields, so the trigger checks with one
script against the next real run. Design + seam facts in
[docs/repro-tiebreak-design.md](docs/repro-tiebreak-design.md).
No code changed.

## 2026-11 — ACP server mode (roadmap item 37)

The engine is now an Agent Client Protocol server: `loom-acp` speaks
newline-delimited JSON-RPC 2.0 on stdio, so Zed (and every other ACP
client) can drive loom as an external agent. The stdout question this
feature opened with is settled by the spec itself: ACP v1 defines
stdio as the only transport and mandates that stdout carry nothing
but valid ACP messages (stderr is sanctioned for logs) — so the
protocol owns stdout in server mode, `tracing` stays stderr-only, and
`loom run`'s stdout is untouched.

- new `crates/loom-acp` (loom-core only, ADR-021): `initialize` /
  `session/new` (one engine per ACP session on the session's `cwd`,
  credentials identical to the CLI's) / `session/prompt` (one task to
  completion; engine events forwarded as `session/update` in emission
  order — a per-prompt forwarder drains before the response, so chunk
  order is wire-guaranteed) / `session/cancel` (task hard stop, the
  session survives, the prompt resolves `Cancelled` per spec)
- event mapping: message/thought chunks, tool calls with a kind table
  and head-bounded content, todo list to plan; internal harness
  telemetry never reaches the editor
- new `EngineOverrides.ask` seam: a policy `Ask` verdict bridges to
  the client's `session/request_permission`, failing closed on deny,
  cancel, or transport failure; `None` keeps today's fail-closed
  default byte-identical
- offline tests: mapping units, in-process Channel end-to-end runs
  with a scripted provider (ordered updates + end_turn, unknown-session
  rejection, cancel-mid-hang), and a real-binary stdio smoke asserting
  every stdout byte parses as JSON-RPC
- determinism fix surfaced by the new dependency: `agent-client-protocol`
  enables serde_json's `preserve_order`, which feature unification had
  started flipping into every workspace build — silently changing the
  failure ledger's and the analytics' canonical call-identity keys
  (two calls differing only in JSON key order would stop matching).
  Canonical serialization now sorts object keys recursively
  (`loom-kernel::canonical`), byte-identical to before in default
  builds and order-independent in unified ones

Zed wiring: `agent_servers: { "loom": { "type": "custom",
"command": "loom-acp", "args": ["--provider", "...", "--model",
"..."] } }`. Design and verified API facts: docs/acp-design.md;
roadmap item 37 records the open tails (editor-forwarded MCP servers
not attached; session load/resume not exposed).

## 2026-11 — Argument-provenance gate: evidence-based deferral (roadmap item 38)

Measured before building, deferred on the kill criterion: the
verbatim-fragment provenance signal cannot discriminate benign from
adversarial flows in this loop. Across all 15 recorded sessions
(43 sensitive calls, 120 string arguments, independently
re-verified), fragment-sharing with prior tool output at K=32 is
the norm: every `edit_file` argument (36/36 — old/new anchors are
copied from the file being edited; benign-derived rate 100% against
a pre-registered 10% ceiling) and 21 `run_command` arguments, all
workspace-root paths legitimately reused into `path`/`dir`/`workdir`
after appearing in command output. Zero instruction-like flows into
`run_command`, zero writes to trusted paths. Enforcing would refuse
legitimate work; even record-only mode fires on essentially every
command. Revisit triggers and seam facts recorded in roadmap item
38 (adversarial corpus recorded through loom, or a semantic
provenance signal). Shipped instead: [docs/threat-model.md](docs/threat-model.md)
(assets, trust boundaries, attacker model, defense map — the gap
analysis that motivated the check) and
[docs/provenance-design.md](docs/provenance-design.md) (CaMeL
adaptation, pre-registered decision rule, full measurements). No
code changed.

## 2026-11 — Escalation-by-fork: evidence-based deferral (roadmap item 36)

Measured before building, deferred on the kill criterion: the stall
trigger population is empty on every measurable surface. Interactive
corpus (15 sessions, 16 tasks, 3,255 events): zero organic zero-progress
nudges, zero failed-call-loop nudges, zero edit-stall breakers — all 6
recorded `loop_nudge` events are budget notices from max-turns=1 smoke
probes (5) or a changed-files notice in a task that recovered and
completed (1). Both task failures are `model_error` (rate limit), which
retry backoff already owns and a fork would re-run into while paying.
Eval-side runs are `--no-save`, and the one recorded sweep shows no
stall. Revisit trigger recorded in roadmap item 36 (a task that stalls
after its nudge, and tier-3 pre-image restore — both must exist); seam
facts (`SessionStore::fork`, per-apply pre-images) recorded there for
that build. No code changed.

## 2026-11 — SWE-bench Multilingual Rust slice (roadmap item 35)

A second benchmark surface: the 43 Rust tasks (7 repos: tokio, bat,
axum, ruff, nushell, coreutils, ripgrep) of the 300-task multilingual
set, run by the new `multilingual-run` orchestrator with the Verified
sweep's isolation model — one container per (instance, run), the frozen
v5 prompt shared byte-identical (pinned by a test against the Verified
builder), and the row's own prebuilt image name straight from the
dataset (pulled images are scoring-ready, no retag). The container
script gains the Rust toolchain (`cargo`/`cargo-fmt`/`rustc`/`rustup`)
as a separately frozen, sha256-pinned constant whose post-heredoc bytes
are pinned equal to the Python script's. Slice integrity gates (300
rows, 43 tasks, `parse_log_cargo` everywhere, well-formed image names)
abort before any spend; provenance records the dataset sha256, the
`rust-repos-v1` selection rule, and both script hashes; scoring stays
official-scorer-only via `swebench eval multilingual`. The Verified
runner's frozen bytes are untouched (`script_override: None` keeps its
docker argv byte-identical). Facts were verified against the live
dataset and registry before building (300/41 repos — the website's
"42" overcounts; 7/7 Rust prebuilts spot-checked). No live sweep was
run: the runbook (pilot go/no-go gates, gold validation, measured-cost
anchors, the item-1 frozen-subset audit remainder, and a plan-only
full-Verified doc) is in `docs/eval.md`; design in
`docs/rust-bench-design.md`.

## 2026-11 — LSP rename fallback: evidence-based deferral (roadmap item 34)

The planned `--lsp` fast-path fallback — text-path rename declines on a
target-name collision, resolve the one declared symbol via tree-sitter,
`prepareRename`/`rename` through the E2 write path — was measured before
building. The stored corpus (15 sessions, 16 tasks, 3,255 events) holds
zero rename-grammar asks: all 13 `fast_path_declined` events are
`no-intent-match`, so the trigger never fires today. A probe fixture
battery against the real matcher (8 asks: 3 clean solves, 4 collision
declines, 1 zero-occurrence) confirms the fallback is conditionally
useful but the mix is authored; rust-analyzer on this repo measured
0.04 s initialize / ~2 s first semantic reply / 4.1 s full index if it
ever runs. Deferred with a recorded revisit trigger; no code changed.

## 2026-11 — Machine-applicable compiler fixes (roadmap item 33)

Opt-in `loom run --autofix`: after a failing local cargo verify — the
standalone `verify` tool or the verify fused into `edit_file`/`write_file`
— one fix round applies rustc's own `MachineApplicable` suggestions
(message and children spans), never guesses, and keeps the edits only
under a never-worse gate.

- Workspace-confined: every suggestion span resolves through the
  escape-proof confinement walk; out-of-workspace targets are refused
  and overlapping edits within a file are skipped, both counted.
- Snapshotted and reversible: `BeforeImage`s for every touched file
  before splicing; the exact same command re-runs under the same
  limits and sandbox; if the diagnostic count increases — or a failing
  re-run produces nothing parseable — the files are restored
  byte-for-byte.
- Observable: the tool result gains a bounded `--- autofix ---` +
  `--- re-verify ---` section, `ToolEffects` records files,
  before-images, and the re-run command (`autofix` effect), and the
  event stream carries `autofix_applied` (event schema 13 → 14,
  additive with serde defaults; `kept: false` = a reverted attempt,
  still traced).
- Honest defaults: off unless the flag is set — the registry is
  byte-identical without it, the frozen SWE-bench protocol and the
  bare-loop baseline are unaffected, and container-runner and non-Cargo
  ecosystems skip the round with a note. Evidence gate (see
  [`docs/autofix-design.md`](docs/autofix-design.md)): real `cargo
  check --message-format=json` over 24 agent-caused error classes →
  9/25 diagnostics machine-applicable (36%).

## 2026-11 — Offline counterfactual context replay (roadmap item 32)

Funded measurement without funded spend: the context projection is a pure
function of (session, config, estimator), so recorded sessions re-compile
under counterfactual `LOOM_*` prune settings with zero model calls.

- `loom replay-context TRACE_DIR|SESSION [--set KEY=VAL…]` — replays a
  `loom run --trace` export (or a stored session, `--provider` required)
  turn-by-turn through the real `PruningContextCompiler` at the exact
  compile points the live loop uses, carrying prune-checkpoint state
  forward like a live run. Reports per-turn input tokens with census
  split, freezes and reclaimed tokens, and a cache-prefix-stability
  metric (common byte prefix of consecutive compiled requests ÷
  previous length — a drop is a cache-bust proxy), plus
  swebench-contrast-style paired baseline-vs-overlay deltas. Overlay
  keys: the five `LOOM_PRUNE_*` selfopt seams plus replay-only
  `age_mask_turns`, `phase_mask_turns`, `elide_turns`, `elide_reasoning`,
  `elide_assistant_text` (`off` disables an optional knob).
- Self-validity is the trust contract: replaying a trace under its own
  config must reproduce the recorded census and prune events, else the
  tool prints `VALIDITY: FAILED`. Traces recorded under an older
  `event_schema_version` print `NOT ASSERTABLE` for census/prunes
  (measured generation drift: `traces/smoke`, schema 3 vs 13, 8
  tool-result tokens); turns are still compared.
- LLM handoff compaction is non-replayable: when an arm overruns past
  rescue it stops and reports `handoff-required` instead of faking a
  model call. Every invocation prints the standing limitation — the
  transcript is fixed, so replay measures token/cache cost only, never
  task success.
- `selfopt --pre-probe TRACE_DIR…` (default off): rejects
  projection-affecting proposals whose projected median input-token
  improvement cannot clear the adoption gate before any docker probes
  are spent — same `ADOPT_MIN_TOKEN_IMPROVEMENT_PERCENT` constant,
  tighten-only. Budget-only overlays and trace-less runs are never
  rejected by the pre-probe.
- Engine seam: `loom_engine::replay` (reached through `loom-core` per
  ADR-021); `ContextInput::new` constructor added for out-of-crate
  callers. No event-schema change; no behavior change to any live run.

## 2026-11 — Deterministic failure-to-fix lesson mining (roadmap item 20.4, remaining half)

The second half of item 20.4 (the skill retirement rule shipped above):
recurring failure→fix patterns are mined from stored transcripts with
no model authorship, so the loop closes without a funded model.

- `mine_lessons` in `loom_kernel::lessons` (pure, deterministic,
  published thresholds): a *recovery* is a same-tool success within
  8 tool results after a failure in the same session; a pattern mines
  at ≥3 occurrences, ≥2 recoveries, ≥2 distinct sessions, one short
  procedural statement per (tool, failure), name-ordered, capped at 16.
  Cancelled calls never count. `MinedLesson::is_live` re-checks the
  thresholds for the facts seam.
- `loom lessons [--workspace DIR] [--dry-run] [--json]`: mines the
  stored sessions and atomically writes `.loom/lessons.json`.
  Re-mining replaces the store, so patterns that stop clearing the
  thresholds are evicted; an empty history writes `[]`.
- `KnownFacts.lessons` (kernel, serde-defaulted) renders
  `lessons (evidence-gated rules from past sessions):` with evidence
  counts, capped at 16. `FsFactsSource::with_lessons` reads the store
  with re-validation (known failure kind, bounded statement, still
  live) and degrades to empty on a missing or corrupt file. Wired
  through `EngineConfig::lessons` / `loom run --lessons`, off by
  default, never in the bare-loop arm.
- Model-authored lessons with paired-run contrast evidence stay open
  (the funded authoring loop); this ships the deterministic floor the
  roadmap's evidence rule can defend today.

## 2026-11 — Skill retirement rule (roadmap item 20.4, gap 2)

The telemetry gap's handoff: `SessionStats.skills` now drives a
lifecycle verdict, so low-value skills retire on evidence instead of
by opinion.

- `SkillStats::retirement_verdict` in `loom_kernel::analytics` (pure,
  deterministic, four published constants): **retire** on failures
  only, failures outweighing successes on real evidence, or bytes
  delivered with no successful use at all; **watch** when bytes
  delivered exceed 1 KB under 8 successful calls (expensive for how
  seldom it is used); **keep** otherwise. Malformed-argument tallies
  under the `"?"` key retire with the only state they can have.
- `loom stats` prints `[retire]` / `[watch]` beside the per-skill
  numbers (`keep` stays silent — no signal) and adds `verdict` to
  every JSON skills row. The rule is advisory: it never hides,
  ejects, or rewrites a skill; the operator acts on it.
- `skill_retirement_verdicts` folds a whole `SessionStats` into the
  name-ordered verdict list.
- The deterministic failure-to-fix miner that completes 20.4 is the
  entry above; model-authored lessons with paired-run contrast evidence
  stay open (the funded authoring loop).

## 2026-11 — Rewind rollout step 2: tier-1 start checkpoint + `--restore-workspace` (roadmap gap 1, items 15/22)

Implements step 2 of `docs/rewind-design.md`: the workspace can now
be restored to the state it was in when the session started.

- `StartCheckpoint` + `SessionStore::record_start_checkpoint` /
  `start_checkpoint` in the kernel trait, `MemorySessionStore`, and
  `SqliteStore` (schema v4 `start_checkpoints` table). `loom run`
  records it at session start via a new `workspace.rs` helper: a
  clean checkout stores the git HEAD (the exact tier-1 restore
  point); a dirty start, a non-git workspace, and a git-less host
  store the refusal reason instead — honesty over guessing (tier 0).
  The checkpoint travels with forks: it describes the lineage's
  workspace, so a fork's restore point is the same as its source's.
- `loom rewind SESSION --at IDX --restore-workspace --to-start`
  resets the tree to the recorded HEAD. Every provability check
  (HEAD exists, workspace still a work tree, the commit is still
  available locally) runs read-only before the fork, so a refused
  restore leaves nothing half-done. The restore writes a recovery
  snapshot (`git add -A && git diff --cached`) to
  `<workspace>/.loom/rewind/<timestamp>.patch` first, keeps it
  indefinitely, and excludes `.loom` from `git clean` so the
  snapshot survives its own restore (invariant 2/§5).
- The boundary listing now prints the session's provable restore
  state (`workspace restore: to-start <head>` or the recorded
  refusal reason), so the choice of boundary is made knowing what
  `--restore-workspace` can and cannot do.
- Step 3 (per-write before-images at the tools seam) remains.

## 2026-11 — Rewind rollout step 1: `loom rewind` (roadmap gap 1, items 15/22)

Implements step 1 of `docs/rewind-design.md`: rewind forks, never
truncates, and touches no workspace state.

- `SessionStore::fork(source, boundary, new_id)` + `fork_of` in the
  kernel trait, `MemorySessionStore`, and `SqliteStore` (schema v3
  `forks` table; the copy is one transaction, items keep their indices,
  task records/todos/events stay with the source). New
  `StoreError::Leased` — the SQLite fork refuses while a live
  single-writer lease holds the source, so a fork never races a moving
  transcript tip.
- `loom rewind SESSION [--at IDX]`: without `--at`, lists
  conversation-valid boundaries (user messages, assistant turns, tip)
  with the files the dropped region touched (recorded effects only);
  with `--at`, forks and prints the `loom run --session` continuation
  line. Mid-turn indexes refuse. `loom sessions` marks forks with
  `[fork of SRC @ IDX]`.
- Steps 2 (git-clean start checkpoint + `--restore-workspace`) and 3
  (per-write before-images at the tools seam) follow the spec's
  rollout order.

## 2026-12 — Execution-based best-of-N selection (roadmap item 29)

Research-grounded (arXiv 2501.14723, 2407.21787: the selector, not
coverage, caps best-of-N value; 2608.03961: weak selectors can make
Best-of-3 worse than Best-of-1).

- `verify_selection` (default on; `--best-of-no-verify` to opt out):
  after the rollouts finish, the fixed-table suite (cargo test / npm
  test / make test ...) runs once per patched candidate worktree
  under the rollout semaphore. Failing candidates are dropped before
  item 21's ranking; no verdict (no ecosystem, unreadable policy)
  never drops.
- `RolloutReport.suite_passed` per rollout; `selection_note` on the
  report with verdict count, drops, and rank ties (broken
  deterministically by rollout index). Both in JSON and text output.
- `verify`: `Ecosystem` and `detect_ecosystem` are public;
  `VerifyTool::suite_verdict(root, cancellation)` runs the fixed
  table once and returns `Option<bool>` (None = no verdict).

## 2026-11 — Checkpoint/rewind spec note (roadmap gap 1, items 15/22)

`docs/rewind-design.md` — the deferred spec for restoring code +
conversation to a chosen turn. Findings locked in:

- Premise corrected: conversation state is derivable at any boundary
  (append-only transcript, stable `ItemIndex`); code state is not —
  `ToolEffects` records paths, never content, and reverse-replaying
  edits is not honest determinism. Only the git-clean session-start
  checkpoint is exact today.
- Design: rewind is a **fork**, never a truncate — new
  `SessionStore::fork(source, boundary, new_id, provenance)` copies
  items `[0..boundary)` in one transaction, indices preserved, task
  records/events/todos not copied, fork lineage surfaced in
  `loom sessions`. Lease guard refuses in-flight sessions.
- Code restore tiered by what is provable: tier 0 refuses, tier 1
  restores the session-start git checkpoint (no engine work), tier 2
  captures per-write before-images at the ADR-012 tools seam
  (content-addressed into the artifact store) — the engine iteration
  that makes arbitrary-boundary rewind exact, named now so it lands
  without redesign. Every tree mutation writes a recovery snapshot
  first; refusal beats best-effort.

## 2026-11 — Skill telemetry in `loom stats` (roadmap gap, feeds item 20.4)

Per-skill usage frequency and context cost, derived from the durable
transcript alone (no new seam, no engine change) — the evidence the
skill lifecycle rule (retire low-value skills) needs.

- `SessionStats.skills: BTreeMap<String, SkillStats>` in
  `loom-kernel/src/analytics.rs`; `SkillStats` = `loads`,
  `resources` (bundled-file reads), `failures`, `delivered_bytes`
  (bytes delivered into context). Keyed by the menu name the model
  asked for; calls with no parseable name land under `"?"`.
  Outcome-joined by call id in `session_stats`, so attempts that
  failed never pay bytes; cancelled loads count nowhere.
  `#[serde(default)]` keeps pre-field JSON loadable; `SessionStats::add`
  folds per-skill maps for store-wide totals.
- `loom stats`: human output gains a `skills:` line (one summary per
  skill, name order, e.g. `skills: deploy 0 loads, 1 resource, 39
  bytes delivered; release 2 loads, 0 resources, 36 bytes delivered`);
  omitted entirely when no `load_skill` call exists, so skill-free
  stores keep their exact old output. `--json` totals gain a `skills`
  array (`name`, `loads`, `resources`, `failures`,
  `delivered_bytes`); per-session rows serialize the map via
  `SessionStats`.
- Unknown-name misses count as `failures` under the requested name —
  the stale-menu/retirement signal.

## 2026-11 — Frozen-subset suite audit, structural pass (roadmap item 1)

Research-grounded (UTBoost, arXiv 2506.09289: amplified SWE-bench suites
caught 345 erroneously-passing patches; 24.4% of Verified leaderboard
entries affected — so the frozen 100's official P2P/F2P verdicts are
hypotheses, not ground truth).

- `loom_eval::suite_audit` + `suite-audit` bin: two deterministic
  passes, no model, no network. Structural — per-instance suite shape
  (`f2p`/`p2p` counts, gold hunks, added test lines) with weak flags
  (`suite_small`: f2p+p2p ≤ 2; `no_new_tests`: test patch adds nothing
  test-looking). Mutant — every single-hunk-dropped gold patch staged
  as `mutants/mutant-<k>/predictions.jsonl` for the official scorer;
  weak-confirm rule: an instance whose every mutant still resolves has
  a suite that cannot catch a partial fix.
- `--repos`/`--per-repo` selection mirrors `swebench-run`
  (`select_instances`), so the audit covers exactly the frozen subset;
  `audit_dataset` stays pure while the bin stamps the artifact's
  provenance block (method version, dataset sha256, selection rule,
  runner version — same attributable-measurement rule as sweep
  reports).
- Ran on the frozen 100 (dataset sha256 774efa6c…, method v1):
  **36/100 weak by suite shape** (sympy 10, sphinx 10, django 7,
  astropy 5, scikit-learn 4), **49/100 unmutable** (single-hunk gold),
  **259 mutants staged as 45 predictions files** under
  `target/eval/suite-audit-v3-100/`. Artifacts: `suite_audit.json`
  (rows + provenance), per-mutant predictions, README with the scorer
  loop.
- Remaining (deliberately not run here): the docker mutant re-grade
  (~259 scorer runs, linux box) to confirm/refute the 36 hypotheses;
  any headline that flips is re-gated (docs/eval.md § suite audit);
  then weak flags wire into live sweep reports' provenance.
- docs: eval.md gains the suite-audit section (usage, artifact,
  weak-confirm + re-gate rules); roadmap item 1 records status.

## 2026-11 — Vary-the-harness best-of-N (roadmap item 24)

Research-grounded (Harness², arXiv 2610.14224: harness edits diversify
rollouts as much as approach hints, without paying for a second model).

- `--best-of-vary` / `BestOfNConfig.vary_harness` (default off):
  child 0 keeps the config (baseline anchor and shared-prefix
  rollout); later children cycle terse (halved read/command tool
  budgets, 1-line edit echo, `Low` reasoning effort) and verbose
  (doubled budgets, 6-line edit echo) variants.
- Deterministic in child index — reruns reproduce the fleet;
  `harness_note` on the report, printed in JSON and text output.
## 2026-11 — Phase-aware retention (roadmap item 10)

Research-grounded (TokenPilot, arXiv 2609.17133: lifecycle-aware
eviction beats recency — exploration reads lose most of their value
once the agent starts editing).

- Writing phase = any file written/deleted within the last 3 turns
  (deterministic classifier, no model call, not a sweepable knob).
- New `WritingPhase` stub reason (event schema v13): during the
  writing phase, stub successful read-only results older than
  `phase_mask_turns` turns. Pass runs after turn-age masking, behind
  the same reclaim gate and checkpoint freeze.
- `PruneConfig::phase_mask_turns` (default `None` = off), env
  `LOOM_PHASE_MASK_TURNS`, selfopt knob floor 1 / ceiling 16.

## 2026-11 — selfopt tiers, hard-first coreset, promotion split (roadmap item 20.5)

Research-grounded: HarnessPro (arXiv 2610.26770) beats RHO by +2.0 pp
pass at −26.1% cost shipping a tiered product instead of one winner;
RHO's hard-task coreset (arXiv 2606.05922) concentrates probes on
prior-failure instances; ParetoSaddler (arXiv 2611.02079) splits
candidate promotion from deployment selection.

- `selfopt --tier lite|heavy` (default heavy): lite exports the best
  single adopted overlay, heavy the re-probed merge — both earned
  their own probes, nothing unverified in between.
- Report gains a Pareto-frontier table over (input, events,
  failures); `Decision` carries its gate metrics.
- Instance selection is hard-first: prior-failure instances, then
  total baseline input tokens descending (`order_instances`).
- Promotion/deployment split: proposals that pass the input and
  failure gates but trip only the events gate are `promoted` in
  ledger and report (kept as candidates) instead of discarded;
  `LedgerEntry.promoted` serde-defaults, old ledgers load unchanged.
  The arithmetic adoption gate still rules deployment.
## 2026-11 — Shared-prefix best-of-N fork (roadmap item 28)

Research-grounded (SWE-Replay, arXiv 2601.22129: −17.4% cost, +3.8%
resolve over naive parallel scaling): fork parallel rollouts from one
shared exploratory prefix instead of turn 0, so the shared turns are
paid once and hit the provider prefix cache in every child.

- `--best-of-prefix-turns T` (with `--best-of`) runs one prefix rollout
  in worktree 0 under a hard T-turn ceiling, then seeds its session
  database and working-tree patch into every sibling; all N rollouts
  continue that session with identical steering input.
- Default off; report gains a `prefix_note` with the once-paid spend.
  Fail-closed: prefix open/provider errors or cancellation abort the
  orchestration and clean the worktrees.


## 2026-11 — Per-task tool-menu policy (roadmap item 30)

Research-grounded (empirical harness study arXiv 2609.20804;
TokenEconomizer arXiv 2610.22732): pruning on deterministic facts saves
schema tokens with zero wrong-tool risk, and answering edit stalls with
context beats answering them with retries.

- `symbols_overview`/`replace_symbol` are pruned at engine open when
  the workspace's facts scan finds none of Rust/Python/TypeScript; an
  opted-in flag no longer registers tools the workspace cannot serve.
- Two consecutive failed edit-family calls on one file inject that
  file's symbol outline (`LoopNudge`, no model call), once per stall;
  any success on the file resets the counter. Inert in the bare-loop
  arm — the baseline surface is unchanged.
## 2026-11 — Symbol-cued search output (roadmap item 31)

Research-grounded (RepoNav arXiv 2609.08355): "correct file, wrong
function" drives most function-level misses, and re-organizing existing
output — not new tools — narrows the gap.

- Every `search` hit now carries `[in Class/method]`, the name-path of
  the deepest enclosing declaration (tree-sitter, item 18 machinery),
  in both the raw listing and the per-file summary form. Lines outside
  any declaration (imports, whitespace) carry no cue — honest absence,
  not a guessed parent.
- Cues are built on the search walk's blocking worker (one capped
  re-read + parse per hit file, never per line), capped at 64 bytes,
  and default-on with a `LOOM_SEARCH_SYMBOL_CUES=0` opt-out mirroring
  the syntax guard.
- Tool description notes the cue; the spec stays inside the output
  budget (6.2 KB total). Sibling maps were cut: more bytes, no
  evidence. Open tail: frozen-subset sweep on whether cues cut
  refine/re-search turns.
## 2026-11 — Staged turn budget (roadmap item 26); event schema v12

Research-grounded (docs/lit-review-2026-11-harness-papers.md; More with
Less arXiv 2510.16786). Ships default-off: the frozen SWE-bench
protocol is byte-identical until a selfopt probe opts in.

- `TurnBudget { initial_turns, extension_turns, max_extensions }` on
  `Agent` (`with_turn_budget`) and `EngineConfig`. `max_turns` stays the
  hard ceiling; the loop starts with `initial_turns` (0 = the full
  ceiling, the previous behavior) and may extend at a spent boundary,
  but only on deterministic progress evidence read from state the loop
  already keeps — a file mutation since the grant
  (`CompletionGate`'s mutation epoch; successful commands do NOT
  count), or unverified mutations pending against the full suite (the
  run truncated inside the completion gate's verify loop — the exact
  interaction that motivated the item). Never a model call.
- Event schema v12: `TurnBudgetExtended { turn, reason, new_limit }`
  with a snake_case `TurnBudgetReason` (`mutation_at_limit` /
  `unverified_work`). Pure marker; replay needs no state from it.
- Sweepable env seams, same purity/warning contract as the budget
  knobs: `LOOM_INITIAL_TURNS` (0 accepted = full ceiling),
  `LOOM_EXTENSION_TURNS`, `LOOM_MAX_TURN_EXTENSIONS` (zero ignored —
  never disable by typo). CLI echoes and warns; selfopt's knob table
  registers all three (the coverage test enforces it).
- The late-budget nudge now reports the *effective* limit, not the
  ceiling, so a staged run hears honest numbers.
- Tests: kernel evidence truth table (room caps, mutation-vs-command,
  pending-vs-settled), engine behavior (extend on write at the limit,
  idle stop, default inert — no event, same request count), env
  layering, v12 serialization. Workspace green, clippy/fmt clean.

## 2026-10-25 — Eval provenance: mixed-build sweeps are refused, not merely disclosed

Follow-up to the honesty audit: the 90/100 headline's real failure mode
(a sweep extended across two engine builds with nothing recording it)
is now mechanically impossible going forward.

- Every sweep report carries a `provenance` block: the sha256 of the
  staged linux `loom` binary (hashed on the host — executing the linux
  ELF there is impossible, and a byte digest is a stronger claim than
  any version string), the digest of the frozen container script, the
  prompt version (`PROMPT_VERSION`), and the runner's package version.
  The binary digest is also dropped at `<eval-dir>/swebench/loom.sha256`.
- `swebench-run` refuses to extend an eval dir whose recorded sweeps
  ran a different build — the exact path that produced the mixed-build
  v3-100 headline now exits with the two digests and the fix (fresh
  eval dir) instead of silently mixing.
- `swebench-contrast` refuses to contrast eval dirs that span engine
  builds (a build-boundary contrast attributes harness changes to
  chance); reports predating provenance warn loudly and pass.
- Tests: sha256 FIPS vector, provenance hashing (digest changes when
  the binary changes), mixed-build refusal, matching/legacy acceptance.
  1108 workspace tests green.

## 2026-10-25 — Best-of-N worktree orchestration (`--best-of`); selfopt; remote MCP

Roadmap item 21 (worktree isolation + merge path), item 20.3, and the
iteration-6 remainder. Research-grounded (docs/subagents-design.md,
docs/selfopt-design.md; Harness² arXiv 2610.14224, GEPA arXiv
2507.19457, remote-MCP landscape survey).

- **Best-of-N rollouts (`loom-engine::worktrees`)**: `--best-of N`
  (clamped 2..=8) runs N full child engines concurrently
  (semaphore-bounded, default 3) on detached git worktrees under
  `.loom/worktrees/` — same task, frozen facts compiler, worktree-local
  DB, per-child provider built from a resolved-once credential.
  Deterministic winner selection: completion (`end_turn`/`fast_path`),
  then fewest failure markers (loop nudges, failed tool calls, task
  failures — Harness²'s all-rollouts-fail fallback taxonomy), then
  turns, then model requests. Winner patch (`git diff --cached`,
  captured from every child even on failure) applied via `git apply`;
  apply failure keeps all worktrees for forensics. Fail-closed outside
  a git repository; cancellation propagates to every child; no
  non-empty patch ⇒ reported no-winner, never a guessed one.

- **`selfopt` (loom-eval)**: offline Propose–Probe–Compose loop over
  existing SWE-bench sweep artifacts. Rule proposer (13 registered
  `LOOM_*` knobs, deterministic halve/double) + one-shot model
  proposer (any provider; reads knob table, per-instance medians,
  failure counts, ledger lessons; strict JSON contract; invalid
  overlays dropped, never clamped). Probes = docker re-runs with env
  overlays via `ContainerSpec::extra_env` — `CONTAINER_SCRIPT` stays
  byte-identical, reserved env names rejected. Adoption gate: median
  input-token improvement ≥5%, event non-regression ≥−10%, failures
  non-increasing. Winning overlays merged and the merge re-probed.
  Lessons enter `selfopt-ledger.json` only with contrast evidence.
  `--dry-run`/`--rules-only` for zero-cost planning.
- **Engine**: `one_shot_provider` + `ProviderHandle`/`build` exported
  so off-loop callers get the same validated provider construction
  (catalog/window/reasoning checks) as the engine.
- **Remote MCP (D4)**: a manifest `command` that is a local relay
  (`ssh -W`, tailscale, TCP shunt) reaches remote servers under the
  unchanged stdio contract — same sandbox (network grant required,
  fails closed), hygiene, pinning, deferral. `LOOM_WORKSPACE`
  (canonicalized workspace root) exported to every spawned server so
  proxies resolve workspace paths (mirrors `CLAUDE_PROJECT_DIR`);
  manifest `env` wins on collision. Tests pin the contract with a
  real TCP relay against a far server.
- MCP client hardening en route: stderr retained as diagnostics only
  (8 KiB tail, never shown to the model), 1 MiB line-cap framing,
  10-page `tools/list` pagination cap, server-initiated requests
  answered for `ping` only (sampling/elicitation/roots refused),
  protocol version exact-match fail-closed, concurrent server fetch
  phase (lockfile writes stay serial).

## 2026-10-25 — Subagents: multi-model collaboration (cascade, cross-check, fan-out)

Research-grounded scout upgrade (docs/subagents-design.md; Cognition,
Anthropic, FrugalGPT, MoA, routing literature). One delegation level
stays — recursion remains structurally impossible — but the single hop
now composes multiple models:

- **Cascade escalation**: `--scout-escalation`/`--scout-escalation-model`
  name a strong model; a deterministic gate (timeout, failed run, empty
  answer, budget truncation, zero `file:line` pointers) re-runs the same
  capsule once on it, both answers returned labeled. No learned judge, no
  chains — one hop, same budgets.
- **Cross-check**: `cross_check: true` runs both models on the same
  capsule and appends an agreement note computed from citation-set
  intersection/diff. The parent model stays the aggregator.
- **Fan-out**: `questions: [...]` (≤3) runs parallel labeled capsules
  (`[scout i/N]`), fail-soft over the cap, never queues.
- **Provenance footers**: every answer ends `(model: X, N turn(s))`,
  counted from the transcript — spend visible at point of use.
- Engine composes the escalation child with the primary's budgets;
  `ScoutConfig::with_escalation`, `ScoutEscalation` exported.
- Clippy hardening en route: LSP `PlanOp` slimmed (flags resolved at plan
  time) and a real bug fixed — `Delete` with `ignore_if_not_exists` on a
  missing file no longer enters the plan (was a guaranteed mid-batch
  rollback before).

Workspace green (40 suites, engine 112 with 11 new scout tests), clippy
clean.

## 2026-10-24 — Residual-risk closure: result hygiene, LSP batch atomicity, skills L3

Closes the three residuals left open by the robustness audit:

- **Result-channel hygiene** (`hygiene.rs`): MCP tool results and LSP
  read-tool output (hover/diagnostics/symbols/references via the shared
  `finish()` choke point) are now stripped of invisible/bidi/zero-width
  characters (Invariant-Labs exfiltration class) while preserving code
  layout — whitespace survives, unlike the description-grade sanitizer.
  `mcp::sanitize_text` reuses the shared char set.
- **LSP WorkspaceEdit atomicity** (`lsp/apply.rs`): all IO preconditions
  (exists/overwrite/missing) checked at plan time; every op captures an
  undo snapshot (original bytes / remove-created / rename-back with
  replaced-target restore). Mid-batch IO failure rolls back the applied
  prefix in reverse order; effects and `didChange` notes fire only on
  full commit. Rollback failures are reported loudly
  ("ROLLBACK INCOMPLETE: …").
- **Skills L3 — bundled resources** (`skills.rs`): dir-shaped skill
  bodies append a bounded "bundled files" listing (depth ≤4, ≤16
  entries, `+N more`); the new `resource` input serves one bundled file
  head-capped under workspace confinement (`..`/backslash/absolute
  rejected). Scripts are data: read, never executed — execution stays
  behind `run_command` policy.

Workspace green (40 suites), clippy clean. Semantic result-content
attacks remain a documented residual (deterministic detection is noise,
per mcp-design.md §6).

## 2026-10-24 — Robustness hardening: spec-compliance + security audit fixes (LSP/MCP/skills/scout)

Deep-research audit against MCP 2025-06-18, LSP 3.17, Agent Skills
conventions, and the 2025-26 multi-agent/security literature; every
accepted finding fixed. Full `cargo test --workspace` green (40 suites),
clippy clean.

- **LSP client (crates/loom-tools/src/lsp/)**: `surface_to_utf8` now
  converts char columns to BYTE offsets for utf-8 servers (was passing
  chars through — wrong positions on multibyte lines; rust-analyzer
  negotiates utf-8); `ensure_open` serialized behind a dedicated mutex
  (didOpen race); PublishDiagnostics cached with `params.version` and
  `lsp_diagnostics` appends a "possibly stale" note when the cache
  lags the open-file version. Known-cosmetic `render_position`
  char-vs-byte display on utf-8 servers documented as accepted.
- **LSP WorkspaceEdit application (apply.rs, rewritten)**: every
  create/rename/delete/edit path now resolves through
  `resolve_within(workspace_root)` — a server-proposed URI outside the
  workspace is refused (write-confusion class closed); two-phase
  plan/apply surfaces all semantic errors (confinement, version
  guard, range/overlap) before any IO; same-position inserts now land
  in array order per spec (bottom-up application previously reversed
  them); zero-copy `str::from_utf8` per edit (was O(n²) lossy rebuilds).
- **MCP client (crates/loom-tools/src/mcp.rs)**: JSON-RPC reader
  classifies by `method` first — a server-initiated request whose id
  collides with a pending client id can no longer be misrouted as its
  response; server-initiated requests are answered deterministically
  (`ping` → `{}`, anything else → METHOD_NOT_FOUND, matching the
  no-sampling/no-elicitation posture); stdout lines capped at 1 MiB via
  `LinesCodec` (oversized lines discarded, stream continues — memory
  DoS bound); timeouts send `notifications/cancelled`; handshake
  validates the negotiated `protocolVersion` and fails the attach on
  mismatch; `tools/call` results render `structuredContent` as JSON
  when the content array carries nothing renderable; `tools/list`
  pagination-cap stop is a loud warning, not silent; the spawn +
  handshake + tools/list fetch phase runs concurrently across servers
  (hygiene/pinning stays serial in manifest order so lockfile writes
  stay deterministic); stderr is captured to an 8 KB ring with a
  `stderr_tail()` accessor instead of `/dev/null`.
- **Skills (loom-tools/src/skills.rs, loom-engine/src/repo.rs)**: both
  file shapes resolve — flat `.agents/skills/<name>.md` and
  `<name>/SKILL.md` (Agent Skills convention; flat wins a same-name
  collision); optional `---` frontmatter (single-line `name:`/
  `description:` subset) is stripped before the body budget and feeds
  the facts-menu one-liner; a frontmatter `name` disagreeing with the
  file stem keeps the skill off the menu (mislabeled ≠ alias). Body
  loading and menu scanning share one parser (`split_frontmatter`).
- **Scout (loom-engine/src/scout.rs)**: parallel-scout cap
  (`SCOUT_CONCURRENCY = 3`) enforced with a `try_acquire` semaphore —
  over-cap calls fail soft with an immediate "at capacity" instead of
  queueing child spends; `with_concurrency` for tests/config.
- **Test harness (tests/mcp_stdio.rs)**: remote mock emits a fresh
  line before its port announcement (libtest's progress prefix could
  glue itself to the port line and wedge the parser); both
  proxy-command tests now pass reliably.

## 2026-10-24 — Fast-path non-Cargo dependency updates: declined on evidence

- Closed the iteration-2 open tail: `update/bump <dep> to <version>`
  stays Cargo-only. Probed the candidate ecosystems (2026-10-24):
  npm's `--package-lock-only --offline` still resolves against the
  registry or cache (`cache mode is 'only-if-cached' but no cached
  response`), `go list -m` demands `go mod download` for any unsummed
  requirement, and pip's resolvers always consult an index — none has
  an offline manifest-only verifier, so the fast path would be
  guessing. Non-Cargo dependency intents keep declining to the agent
  loop; module docs record the rationale and the probe evidence.
- Pinned by `npm_dependency_update_declines_to_the_agent_loop`
  (package.json workspace + dependency intent → declined, manifest
  untouched). Revisit triggers live in the roadmap: an ecosystem
  growing a parse-only verifier, or networked verification getting a
  policy story.

## 2026-10-24 — LSP call hierarchy + $0 turn-economy probe (slice E3)

- `lsp_call_hierarchy` (capability-gated): prepare + incoming/outgoing
  calls in one tool — `direction` selects callers (default) or callees;
  results render symbol names at `path:line:col` with call-site counts.
  Nine LSP tools total behind `--lsp`.
- $0 turn-economy probe (docs/daily-driver.md): rename-heavy fixture
  (`rename` variant in `daily-driver-fixture.py` — 7 call sites across
  5 modules, tests pre-import the new name), real rust-analyzer, three
  labeled runs. All arms success (2/2 tests, zero stale refs) at equal
  exploratory turns (3) — bar met. Attribution split: one `--lsp` run
  never called an lsp tool (16 turns); the labeled rerun elected
  `lsp_rename` once — six documents renamed in a single call, 3 fixup
  edits vs baseline's 20, 14 turns, −48% input tokens, 47.7s. Honest
  conclusion: `--lsp` is no-harm opt-in breadth; the mechanical-rename
  collapse is real when the model elects semantic tools, and the free
  nano-tier model elects them stochastically. Capable-model validation
  remains future funded work.
- Tests: mock-server call-hierarchy arms (prepare/incoming/outgoing)
  and the missing-capability error — 21 LSP integration tests,
  stable across repeated runs. Workspace: 1049 passed, 0 failed;
  clippy and fmt clean.

## 2026-10-23 — LSP rename + format with WorkspaceEdit application (slice E2)

- `lsp_rename` and `lsp_format` (capability-gated; servers without the
  provider fail fast with a clear error). Both are write tools: effects
  record every touched path like an ordinary edit — same review trail.
- `apply_workspace_edit`: servers *advise*, loom's write path *acts* —
  bottom-up per-document edits (later ops see earlier results), overlap
  rejection (overlapping edits in one document error out; LSP spec
  allows losing overlaps, loom refuses silently losing them), version
  stale-guard (server-pinned version below the client's open version →
  reject as stale), `documentChanges` incl. Create/Rename/Delete file
  operations with `overwrite`/`ignoreIfNotExists` honored, legacy
  `changes` map applied in URI order. Utf-16 edit ranges → byte offsets
  → applied on disk text.
- After each applied write, `note_local_write` bumps the open-document
  version and pushes a full-text `didChange` — the server's view stays
  in sync without a watcher thread. `workspace/applyEdit` remains
  **declined** on the wire (E1 stance unchanged).
- Per-server settings serving: `.loom/lsp.toml` `[servers.<name>]
  settings = {...}` is served verbatim to `workspace/configuration`
  (previously a `null` placeholder).
- Tests: mock-server rename (edit + file-move in one change set),
  format, missing-capability errors, settings round-trip — 18 LSP
  integration tests total, stable across repeated runs.
- Honest gaps: callHierarchy + the $0 turn-economy probe remain (E3).

## 2026-10-23 — LSP client + semantic read tools (slice E1)

- Generic stdio LSP client (`async-lsp` + `lsp-types`, the stack Helix
  uses): sandboxed spawn (Seatbelt/bwrap, net-off, no env inheritance,
  kill-on-drop), typed requests with per-request timeouts, deterministic
  server→client handling (workspace/configuration from the manifest,
  registerCapability recorded, applyWorkspaceEdit **declined** — servers
  advise, loom's write tools act; window/* chatter → tracing).
- Breadth by data, not code: built-in `KNOWN_SERVERS` table (rust-analyzer,
  gopls, clangd, pyright, typescript-language-server, zls,
  lua-language-server, bash-language-server) auto-attaches when the binary
  is on PATH and language markers exist (missing binary = warn+skip);
  `.loom/lsp.toml` overrides/extends per project; invalid manifest fails
  closed.
- Six read tools, `--lsp` opt-in: `lsp_definition`, `lsp_references`,
  `lsp_symbols`, `lsp_workspace_symbols`, `lsp_hover`, `lsp_diagnostics` —
  `[lsp:<server>]` provenance, head caps, drift-tolerant input (file path +
  symbol substring OR 1-based line:column), char↔utf-16 position conversion
  (negotiates utf-8; surrogate-pair tests), lazy `didOpen` +
  recent-changes-fed `didChange`/`didChangeWatchedFiles` sync (no watcher
  threads), pull diagnostics preferred with bounded-wait push-cache
  fallback (never stale-as-fresh).
- `PreambleSkip` read adapter: tolerates non-LSP noise (banners, test
  harness progress) before the first framed message — real servers that
  print banners survive too.
- Facts `lsp_menu` slot (mirror of `mcp_menu`); defaults byte-identical
  without `--lsp`; the bare loop never attaches.
- Tree-sitter `--symbols` stays as the zero-dependency floor; LSP is the
  breadth+semantics path (cross-file references, compiler diagnostics).
  Coexistence is deliberate until the E3 probe measures otherwise.
- Tests: 14 integration tests over an in-repo mock LSP server (framed
  Content-Length JSON-RPC, re-exec pattern) + position/manifest/client
  units; real-server rust-analyzer smoke behind an env-gated ignored test.
- Honest gaps: server settings served as `Value::Null` placeholder (per-
  server `settings` manifest key lands with E2); rename (E2) and
  callHierarchy + $0 probe (E3) remain.

## 2026-10-23 — LSP deep research + design pinned (slice E)

- `docs/lsp-design.md`: evidence (Serena's LSP-for-agents lessons —
  symbol paths, multi-stage result shortening, server-quality ceiling;
  async-lsp/tower stack proven by Helix; nvim-lspconfig ≈380 configs as
  the breadth-by-data model) and the pinned design: generic stdio client
  with a built-in server table + `.loom/lsp.toml` overrides (auto-discover
  on PATH + language match, never auto-install), sandbox/manifest reuse
  from MCP, lazy didOpen/didChange sync fed by engine edit effects,
  explicit UTF-8/UTF-16 position conversion, ~8 fixed read tools with
  budget-capped shortening, rename/format as E2 (WorkspaceEdit through
  loom's write path), call hierarchy as E3, codeAction/executeCommand
  excluded (server-chosen execution = the MCP puppet class), $0 probe bar
  = equal-or-better success at fewer-or-equal exploratory turns,
  sandbox-grandchild (flycheck) verification as an explicit gate.
- Roadmap iteration 6 links the design doc.

## 2026-10-23 — Containerized/remote verify runners (slice F, item 23)

- `.loom/verify.toml` `[runner] command` declares the verification
  substrate: `docker run …`, `ssh host …`, anything argv-shaped. No
  shell, no model input — `{workspace}` (embeddable, for `-v` mounts),
  `{program}`, `{args}` (standalone only) are the whole surface. An
  operator declaring the runner is the approval, same trust position as
  `commands.toml`.
- Both verification paths route through it: the standalone `verify`
  tool and the fused edit/write verification. The evidence contract —
  exit status, compiler-message rendering, recent-changes context,
  `CommandEffect` audit — is byte-for-byte the same shape; only the
  substrate moves.
- Honesty: runners execute unconstrained (a docker/ssh command cannot
  work under Seatbelt/bwrap), so every run carries a `verify.runner`
  notice and the full expanded argv in `CommandEffect`. A present but
  invalid manifest fails closed (`invalid .loom/verify.toml: …`)
  rather than silently verifying locally; a missing manifest keeps
  local behavior byte-identical.
- Fixed en route: `edit_file`/`write_file` dropped fused-verify
  notices (e.g. pipe-hold truncation) — now propagated.
- Tests: 7 unit (manifest parse/validation, placeholder expansion
  incl. docker `-v {workspace}:/ws` embedding) + 4 integration (mock
  runner re-exec through both paths, fail-closed manifest). Workspace
  1009/0, clippy 0, fmt clean. Iteration 4 open work is now only
  worktree isolation (item 21, evidence-gated).

## 2026-10-23 — MCP slice D3: deferral probe, 12.4× upfront token cut ($0)

- `docs/benchmarks/mcp-probe-ghmock.rs`: standalone std-only mock GitHub
  MCP server for measurement — 35 tools, ~3 KB schemas each (22.8K est.
  tokens eager, mirroring the real server's ~26K), functional
  `get_issue`, byte-exact definition dump via `LOOM_GHMOCK_DUMP`.
- Probe (both arms $0 nano gateway, daily-driver `fix` fixture, same
  task): deferred surface vs `always_load`-all-35 eager.
  - Both arms completed, 2/2 tests, issue consulted through
    `mcp_gh_get_issue` exactly once in each.
  - Upfront tool tokens (deterministic, advertised bytes/4):
    eager 22,776/request vs deferred 1,832 total → **12.4×**, clearing
    the design bar of ≥10×.
  - Deferred flow: one `mcp_search_tools`, one `mcp_load_tools`
    (exactly `get_issue`), no deadlocks; 14 turns vs eager's 15 —
    deferral added no turns in this run.
  - Whole-run input tokens: 85.1K vs 414.7K (4.9×); per-request average
    6.1K vs 27.6K.
- Protocol + run log recorded in `docs/daily-driver.md` under the same
  honesty rules as eval (fresh fixtures, no rerolls).

## 2026-10-23 — MCP slice D2: deferred tool surface (search + load + idle eviction)


Second slice of `docs/mcp-design.md`: kill the eager-schema token tax.
With `--mcp`, advertised tools are no longer all registered; the model
gets a ~150–500-token facts index plus two deterministic meta-tools, and
real schemas enter the prompt only when loaded. Without `--mcp` nothing
changes (byte-identical defaults).

- Kernel: `ToolRegistry` is now Arc-backed (`register_arc`,
  `into_arc_tools`, `from_arc_tools`); new `agent::ToolSurface` mediates
  between-turn tool mutations — queued tools become visible at the next
  `begin_turn` boundary, idle tools evict after
  `evict_after_idle_turns` (default 8, `0` = never). The loop compiles
  each turn against `base + loaded` (append-only ordering keeps the
  cached prefix stable on load; eviction breaks the prefix only after
  the idle threshold, by design). Evictions are logged, not evented —
  the event schema stays frozen at 11.
- loom-tools: `attach_mcp` returns an `McpAttachment` — meta-tools,
  eager `always_load` tools, the facts-menu text, and the surface.
  `mcp_search_tools(query)` ranks deferred tools deterministically
  (word-boundary/substring scoring over name + description, no model);
  `mcp_load_tools(tools)` queues schemas onto the surface (dedup,
  fail-closed on unknown names). The menu lists ≤64 `name — one-liner`
  entries and points at the meta-tools; `one_liner` strips imperative
  warnings so hijack text never re-enters context via the index.
- Budgets: `ToolBudgets.mcp_idle_evict_turns` (default 8) + env sweep
  `LOOM_MCP_IDLE_EVICT_TURNS` (invalid/zero ignored).
- Facts: `KnownFacts.mcp_menu` renders the deferred-tools index in the
  facts block; `FsFactsSource::with_mcp_menu` bakes it at engine open.
- Engine: `--mcp` attach path feeds the surface to the agent
  (`with_surface`); bare arm and default path untouched.
- Tests: 16 integration tests over the re-exec mock server — eager pin
  + call, full deferred flow (search → load → next-turn visibility →
  call through the combined registry → dup/unknown handling), eviction
  unit tests, menu hygiene (imperative text absent), cap/deny-glob
  ordering, quarantine, cross-server rejection. Workspace 999/0,
  clippy 0, fmt clean.

## 2026-10-23 — MCP slice D1: stdio client, manifest allowlist, hygiene, pinning

First implementation slice of `docs/mcp-design.md`: attach real MCP servers
over stdio, eagerly, behind the `--mcp` opt-in flag. Defaults are
byte-identical without the flag — no manifest, no tools, no change.

- `crates/loom-tools/src/mcp.rs` (new): JSON-RPC stdio client
  (initialize handshake, paginated tools/list, tools/call; reader task
  with id→oneshot dispatch, non-JSON lines tolerated, per-request
  timeouts, kill-on-drop, `tools/list_changed` observed), spawned
  through the existing OS sandbox with `env_clear` + explicit manifest
  env, network off by default.
- Manifest allowlist `.loom/mcp.toml` (`[servers.<name>]`:
  command/env/network/always_load + `[servers.<name>.policy]`
  unknown=allow|ask|deny + deny globs). Missing/invalid manifest
  attaches nothing; a bad server degrades to zero tools while others
  proceed (fail closed, never a panic).
- Ingestion hygiene at tools/list: control/bidi/zero-width characters
  stripped, whitespace collapsed, descriptions capped at 512 chars,
  schemas over 4 KiB skipped (truncating would misdescribe the tool),
  per-server cap of 64 applied AFTER policy/hygiene filters (denied
  tools must not consume allowed tools' slots), cross-server name
  references rejected (shadowing class), imperative phrasing handled by
  verdict (allow → loaded with a visible `[loom: …]` prefix; ask/deny →
  skipped).
- Definition pinning: SHA-256 over name+description+schema into
  `.loom/mcp.lock`; a changed definition is quarantined until the user
  deletes its pin (rug-pull defense). Pins are written on first sight.
- Tool results carry `[mcp:<server>]` provenance, head-capped, isError
  payloads surface as `ToolError::Execution`.
- Engine: `EngineConfig.mcp` (default false) attaches tools eagerly in
  `open_async_with` after the catalog fetch (async side; sync
  `open_with` now threads `extra_tools` through a private
  `open_with_extra_tools`). CLI: `--mcp` on `loom run`, ignored in the
  bare arm.
- Tests (`tests/mcp_stdio.rs`, 13): the mock server is the test binary
  re-exec'd under the real sandbox — clean attach/call/pin roundtrip,
  hygiene gauntlet, cross-server rejection (two-server manifest),
  generation-shift quarantine, per-server cap, deny globs, unknown=deny,
  bad command, missing manifest, plus hygiene units. Divergences from
  the design doc's wording are all stricter and covered there.

## 2026-10-23 — MCP deep research + design pinned (slice D)

- Deep research pass over token-efficiency and security literature for
  the MCP slice; findings and full citations in `docs/mcp-design.md`.
- Token side: five-server setups measured at ~55K tokens of tool
  definitions before work starts (134K observed by Anthropic); deferred
  search-loading (Anthropic Tool Search Tool, RAG-MCP arXiv 2505.03275)
  cuts tool tokens ~85% and *raises* selection accuracy.
- Security side: MCPLIB's 31 attacks, MCPSecBench's 17 (protocol-side
  100% ASR), tool poisoning / rug pulls / shadowing (Invariant Labs;
  5.5% of sampled servers poisoned), parasitic toolchain root cause =
  missing context-tool isolation + least privilege.
- Design pinned: stdio-only, manifest allowlist + lockfile hash pinning,
  ingestion hygiene on untrusted descriptions, all-deferred tool surface
  via `mcp_search_tools`/`mcp_load_tools` with idle offboarding, per-
  server budgets, no sampling/elicitation. Roadmap iteration 6 links it.
- No behavior change yet; implementation phased D1→D2→D3 with a $0
  measurement probe before "done".

## 2026-10-23 — Release hygiene + first daily-driver probe (3/3, $0)

- README flipped from "not usable yet" to an honest early-release state:
  install path (`cargo install --git … loom-cli`), quickstart (`loom auth`,
  `loom run`, custom gateway, `--json`), capability table incl. what is
  deliberately NOT built (interactive surface, MCP/LSP), measured anchor
  (90/100 frozen v3-100 sweep), test count badge (977).
- `docs/daily-driver.md`: repeatable generalization probe — task-set spec
  (seeded fix/implement/refactor in throwaway crates), vehicles ($0 nano
  gateway default, off-peak deepseek option), metrics, honesty rules; the
  fixture generator ships as `docs/benchmarks/daily-driver-fixture.py`.
- First probe run ($0, weak free model): **3/3 success** — 8/11/13 turns,
  zero nudges, zero gate refusals, all `end_reason: completed`; graded by
  `cargo test` + human diff, never by the agent's own claims. One
  spec-fidelity note recorded (byte-based rotation vs "code points" doc).
- Schema-11 forensics (tool argument/result heads) saw their first live
  daily-driver use reading these artifacts.

## 2026-10-23 — Verdict layer: allow/ask/deny over the command policy (iteration 4)

- The manifest was purely an escalation layer: every bare program ran
  inside the boxed sandbox, and an operator could not forbid anything.
  The verdict layer sits in front of it: `[[deny]]` entries refuse
  programs outright, and `[policy] unknown = "allow"|"ask"|"deny"`
  decides unruled programs (`allow` = shipped sandboxed default,
  `deny` = strict mode where only ruled programs run, `ask` = operator
  approval). Deny/rule conflicts are manifest errors, so neither
  silently shadows the other.
- `ask` needs an interactive frontend, so it fails closed today: the
  `AskResolver` seam ships on `run_command`
  (`with_ask_resolver`; `Arc<dyn Fn(&str) -> BoxFuture<'static, bool>>`),
  and item 22's frontend will attach one. Without it, an `ask` verdict
  is a refusal naming the missing frontend.
- The gate applies at all three execution surfaces: `run_command`
  (refusal the model sees and can route around), `verify` drivers
  (fail-closed refusals), and the fast path (silently declines — the
  normal flow then surfaces the refusal). `cargo` stays ruled in every
  manifest, so the shipped engine behavior is byte-identical: pinned by
  test, and the tool description only grows an admission sentence when
  a workspace actually narrows its policy (cached prompt prefixes stay
  stable).
- Tests: parse + conflict + duplicate + invalid-verdict errors, verdict
  resolution table, refused-before-execution ordering, strict mode
  sparing ruled programs, fail-closed ask, resolver approve/decline,
  spec stability. 37 suites green, clippy 0.

## 2026-10-23 — Item 20.2 sweepable tunables: `ToolBudgets` in `EngineConfig` + `LOOM_*` env seams

- Sweeps over the SWE-bench protocol could not vary any output budget
  or pruning knob without editing constants and rebuilding. Every
  per-tool presentation budget now travels in one struct,
  `loom_tools::ToolBudgets` (read head, command head/tail, edit echo
  bytes + context lines, symbols overview, skill body, replaced-symbol
  echo), set at engine registration; the prune policy gained a full
  frontend override (`EngineConfig.prune`) over the per-provider base.
- Two pure env seams layer sweeps over defaults without touching the
  frozen container script: `budgets_with_env` / `prune_with_env`
  (8 + 4 `LOOM_*` vars, names exported as `BUDGET_ENV_VARS` /
  `PRUNE_ENV_VARS`). `loom run` echoes every override it sees and
  warns on invalid values; zero-valued entries are rejected.
- Honesty: `ToolBudgets::default()` is byte-identical to the constants
  the v3-100 sweep ran on (pinned by test); with no env set, prompts
  and behavior are unchanged. The reasoning-schedule slot remains gated
  with item 9.
- Tests: defaults-vs-constants pin, env seam units (valid applies,
  invalid/zero warns, GLM elide-reasoning preserved), and an engine
  integration test proving a shrunken read budget shapes real
  `read_file` output. 37 suites green, clippy 0.

## 2026-10-23 — Structured git tools (iteration 4): `git_status`, `git_diff`, `git_log`

- First slice of the feature-complete program. `run_command` already ran
  git (and reduced its output, item 3), but through the generic exec
  path: the bytes depended on the user's `~/.gitconfig` (aliases,
  colors, `core.quotepath`), and the call was classified as a mutating
  sandbox command. The structured tools pin the invocation instead.
- Fixed global flags (`--no-optional-locks`, `core.quotepath=false`,
  colors and advice off) make output deterministic; the tools are
  read-only porcelain (scout-registry eligible, no commit surface);
  path arguments are workspace-confined; every invocation runs through
  the same bounded sandbox exec path and lands in the transcript as a
  `CommandEffect` audit record. On macOS the sandbox grants git's
  `/dev/null` sink (diff plumbing opens it read-write; the blanket
  Seatbelt write-deny blocked the character device).
- `git_status` parses `--porcelain=v1 -z --branch` into branch plus
  rendered entries (rename/copy records joined with `<- orig`);
  `git_diff` scopes to an optional path, optional `staged`; `git_log`
  takes an optional path and a clamped `limit` (default 20, max 200).
  Non-zero exits (not a repository, bad revision) surface as content
  with the exit status — the `run_command` self-correction contract.
- Registration gated by `EngineConfig::git` / `--git` (default off, so
  the frozen SWE-bench prompt bytes and every existing frontend are
  unchanged); the bare-loop arm never carries them.
- Tests: porcelain parsing (branch, rename, detached HEAD), a real
  repository integration (status/diff/log), non-repo reporting,
  workspace-escape rejection, limit clamping, engine opt-in/default/
  bare registration. Workspace 37 suites green, clippy 0.

## 2026-10-23 — Skills index + `load_skill` (iteration 5, context-compiler seam)

- `.agents/skills/*.md` is now a first-class knowledge surface, loaded
  on demand instead of injected globally — the roadmap's iteration-5
  shape, attached through the existing context-compiler seam (no second
  prompt mechanism).
- The facts block grows a skills menu: name plus a one-line description
  (first heading of each file, flat scan, sorted, ≤64 entries) with a
  `call load_skill <name>` hint — names first, bodies on demand.
- Opt-in `load_skill {name}` tool (`--skills`, `EngineConfig::skills`;
  never in the bare arm, so the frozen SWE-bench protocol is unchanged):
  serves the body under a `# skill: <name>` header at a 16 KiB head,
  rejects path traversal, and an unknown name lists the available menu.
- `KnownFacts.skills` carries the index (`#[serde(default)]` — old
  events deserialize unchanged); `FsFactsSource::with_skills` gates the
  scan so bare/default engines pay nothing.
- Tests: kernel menu render + 16-entry cap + old-JSON compat, tool body
  + truncation + traversal + unknown-name menu (7), engine opt-in
  serving via schema-11 `content_head` + default/bare refusal (2).
  Workspace 37 suites green, clippy 0.
- Learned lessons (item 20.4) will reuse the same seam.

## 2026-10-23 — Tree-sitter symbol tools (roadmap item 18, iteration 6 begins)

- `symbols_overview {path, depth?}` and `replace_symbol {path,
  name_path, body}` join `loom-tools`, backed by tree-sitter grammars
  for Rust, Python, and TypeScript/TSX — the roadmap's answer to the
  search→read→edit wander the G4/G5 probe watched weak models perform.
- Overview renders a nesting-aware, budget-bounded (8 KB, then
  per-kind counts) symbol listing with `Outer/inner` name paths;
  impl blocks are named by their type (methods address as
  `Config/new`); Python replacement spans include decorators; plain
  variable declarators stay out of the listing.
- `replace_symbol` splices whole definition bodies addressed by
  `/`-separated suffix (a leading `/` anchors top level), refuses
  ambiguous/missing matches with candidates listed, re-checks the
  item 5 parse guard before a single atomic write, and reports the
  write through its effects.
- Opt-in everywhere: `EngineConfig::symbols` / `loom run --symbols`,
  default off — the frozen SWE-bench protocol, existing frontends,
  and the bare-loop arm are unchanged until a frontend asks. Engine
  tests pin the gate (opt-in serves overviews; default and bare arm
  refuse the call).
- 17 tool tests (fixtures per language, ambiguity/confinement/guard
  refusal, kind-count fallback) + 2 engine gate tests; workspace 37
  suites green, clippy 0.
- Measurement (do the tools cut exploratory turns?) joins item 1's
  funded-measurement debt; the seam is not gated on it.

## 2026-10-23 — run.json event enrichment (schema 11): forensics the old shape was blind to

- Root-causing the 100-sweep misses exposed a blind spot: `tool_started`/
  `tool_completed` events carried only `{call_id, name}`, and loop-owned
  nudges were not events at all — so transcript greps could not see what
  commands a run actually executed or how the loop shaped it. That blind
  grep produced the "runs never consulted tests" misdiagnosis behind the
  test-consultation nudge.
- Event schema 10 → 11, additive only (readers keyed on `model_completed`/
  `turn_started`/`task_*` are unaffected): `tool_started.arguments` (JSON
  head, 2,000-byte budget), `tool_completed.status` +
  `content_head` (1,000 bytes, covering the `$ cmd` and `exit status:`
  lines), and a new `loop_nudge` event carrying the full injected text
  from all four shaping sites — zero-progress, late-budget, and both
  completion-refusal branches.
- `text_head` truncates on char boundaries with a `[truncated]` marker;
  heads are taken after failure-hint assembly so error paths are visible.
- Tests: `text_head` units (passthrough, boundary, multibyte), event
  round-trip for the enriched variants + `loop_nudge` snake_case tag, and
  the completion-gate integration test now asserts both refusals emit
  `LoopNudge`. Workspace 37 suites green, clippy 0.
- docs/eval.md artifact section updated to describe the forensic fields.

## 2026-10-23 — First bare-vs-full contrast (G4/G5 probe, $0)

- Paired same-task A/B executed on the user's nano gateway (custom
  OpenAI-compatible provider, `kilo/nvidia/nemotron-3.5-lightning:free-1M-txt`)
  after two free vehicles failed: NIM's shared 40 RPM cap rate-stormed
  every sweep at any `-j` (structural, not model signal), and the
  OpenRouter key string proved invalid (401 on every probe).
- 5 instances × 1 run per arm, official scorer both arms,
  `swebench-contrast` over the paired artifacts: **full 1/5, bare 0/5**
  — the single resolution (scikit-learn-14141) belongs to the harness
  arm, which spent +71 turns iterating it past the completion gate
  until the patch scored; the bare arm exited earlier with a failing
  patch. Three full-arm runs hit the 100-turn ceiling in
  run_command-heavy wander loops — the weaker-model population the
  G4/G5 claim is about. Cache 91.5–92.3%; $0 spend.
- Honest scope: N=1 × 5 is far below the N≥5-medians maintenance bar —
  a directional probe, recorded in roadmap item 1, not maintenance
  evidence for the items 4/5/6/8/10 levers.

## 2026-10-23 — Iteration 3 begins: read-only scout (roadmap item 19)

- The item-19 seam shipped: `EngineConfig.scout` (opt-in `ScoutConfig
  composes a child `Agent` on the scout's own provider/model, a read-only
  registry (read/list/search/artifact; no writes, no shell, no recursion —
  the child has no scout tool), `loop_shaping` off, and a plain append-only
  compiler. Registered as a `scout` tool in the parent registry only when
  configured and never in the bare arm.
- `ScoutTool` runs one level deep: capsule prompt (question + optional
  focus, output contract), fresh session, own `TaskControl`, raced against
  the wall-clock timeout and the parent's cancellation token; the final
  child answer is truncated to 1 KB on a char boundary with a marker. All
  failure paths (timeout, cancel, child error, empty question) return a
  tool result, never a panic.
- CLI: `loom run --scout PROVIDER --scout-model MODEL` (pair required,
  ignored under `LOOM_BARE`); `ScoutConfig` re-exported from `loom_core`.
- Kernel: `ToolBatch::execute`'s wave futures now build via a named
  `run_wave_item` fn instead of a closure-returned async block —
  behavior-identical code motion required because a tool nesting
  `Agent::run_task` (the scout) sends the `Send` witness through the
  old shape and trips rustc #102211 ("implementation of FnOnce is not
  general enough"). Kernel suites unchanged (green).
- Tests: six scout suites (capsule content, truncation bounds, child
  round-trip, timeout, parent cancellation, empty-question rejection)
  over a recording fake provider; workspace 37 suites / 919 passed,
  clippy clean. Delegation economics stay parked with item 1's
  funded-measurement debt; items 21/24 not started (21 waits for 19 to
  pay).

## 2026-10-23 — Iteration 2 closes: bare-arm seam + paired contrast reporting

Roadmap item 1's two zero-cost obligations, shipped and validated; the
funded-measurement debt is recorded in the roadmap instead of run thin.

- `swebench-run --arm full|bare` (env `LOOM_EVAL_ARM`): the bare arm
  forwards `LOOM_BARE=1` through the frozen container script — byte
  identical in both arms, asserted by test — and the CLI applies
  `EngineOverrides::bare_loop()` (facts, pruning, completion gate,
  failure ledger, fast paths all off). Per the ADR-008 split the engine
  never reads the env var; embedders assemble their own overrides. Run
  each arm in its own `--eval-dir`; the arm is recorded in the sweep
  summary.
- `swebench-contrast` (new loom-eval bin, roadmap item 1): paired
  same-task contrast over artifacts that already exist — two official
  scorer reports plus their eval dirs render per-instance outcome
  glyphs, win/loss/tie, and Δturns / Δinput / Δoutput / Δrequests /
  Δcost (run-1 metrics; optional per-M pricing flags). Validated on the
  v3-100 vs post-fix overlap (6 shared instances): 3→5 resolved, 0
  wins / 2 losses / 4 ties — matches the scorer verdicts exactly.
- Supporting readers in `loom-eval::swebench`: `run_turns` (counts
  `turn_started` events — `task_completed` carries no fields),
  `run_metrics`, `scorer_outcomes` (wrapper-report shape, sticky
  resolution, skips never-submitted keys).
- Roadmap: iteration 2 marked done 2026-10-23; current-state block
  refreshed (deepseek-flash funded adapter, v3-100 90/99, balance
  $1.12); recorded debt — N ≥ 5 re-runs for items 4/5/6/8/10 ≈ $3+,
  first bare-vs-full contrast (10 × 2 × N=2) ≈ $0.84, both beyond the
  current balance and deliberately not run thin (2026-10-23 decision).

## 2026-10-23 — Malformed tool-call recovery + test-consultation nudge

The 100-instance sweep surfaced a new failure class: the model
occasionally emits a tool call whose `arguments` are not a valid JSON
object (truncated mid-stream, glued fragments, bad escapes). The wire
adapters treated that as a fatal protocol error — `[protocol] tool call
with unparseable or non-object arguments` — killing the whole task even
though every field-standard agent loop (OpenAI, Anthropic) feeds the
parse error back as a tool result and lets the model reissue the call.
Loom now does the same:

- Adapters (OpenAI wire incl. DeepSeek/custom riders, Anthropic wire)
  **salvage** an unparseable call into a real `ToolCall` whose arguments
  are a placeholder object `{\"_loom_malformed_arguments\": \"<raw
  excerpt, bounded>\"}` — no schema change, no event-version bump, and
  the assistant turn still commits verbatim so the append-only prefix
  (and with it the provider cache) stays intact.
- The engine refuses to dispatch a salvaged call: it never runs, no
  tool events fire, and the model receives an `InvalidInput` error
  result naming the raw text and asking for a well-formed reissue. The
  failure ledger still refuses an exact repeat.
- Bounded: three consecutive turns consisting *entirely* of salvaged
  calls fail the task (`model emitted malformed tool-call arguments in
  3 consecutive turns`) before the third commit — a model that cannot
  produce one well-formed call is stuck, not recovering.
- Engine behavior, not the frozen SWE-bench prompt — same category as
  the 429 retry, no baseline invalidation.
- **Test-consultation nudge.** A hypothesized miss class — finishing
  without ever running the project's tests — turned out to be empty on
  this suite (corrected transcript analysis showed every miss run had
  run suites; the actual gaps were hidden acceptance criteria). The
  mechanism stays as a bounded general guardrail: the roadmap-item-8
  completion gate also refuses the first EndTurn when files changed but
  no test-like command ran all task (any `$ …` transcript line
  mentioning "test"), with a once-only nudge to run the affected
  module's existing tests ("if a failure predates your change, note
  that and finish"). Both refusals are one-shot, worst case two nudge
  turns. astropy-7336 (harness-owned test-file rename conflict) is not
  addressable generically — editing tests is legitimate in general —
  and stays benchmark tax.
- **Validation (official scorer).** Malformed class (django-11211,
  scikit-learn-14141, sympy-13974, rebuilt binary): **3/3 resolved** —
  no salvage event recurred (the class is stochastic), so this is
  do-no-harm plus fresh sampling, not a live recovery demo.
  Test-consultation sweep (astropy-14369, django-11239, sphinx-7748 +
  resolved controls astropy-12907, django-10097, sphinx-10323, binary
  with both mechanisms): **controls 3/3 held; django-11239 and
  sphinx-7748 resolved; astropy-14369 still fails** exactly the
  `test_cds_grammar_fail[km/s.Mpc-1]` case the scorer's test patch
  adds — hidden acceptance, information-gap. The nudge fired in zero
  of the six runs (all ran tests early), i.e. inert in practice; the
  two flips are fresh-sampling outcomes, not nudge effects. Corrected
  miss map for the 100-sweep: 3 malformed (fixed), 5 information-gap
  (13977, 10614, 11510, 14369, 11239), 1 competence-detail (7748),
  1 benchmark tax (7336).
- Fourth measurement (2026-10-22/23, prompt v3, deepseek-flash, second
  50 = dataset rows 11–20 of the same five repos, `--jobs 2`):
  **100-instance total 90 resolved / 99 completed** (batch 1 47/50,
  batch 2 43/50). Old-50 misses all repeat (astropy-13977 turn-budget,
  sphinx-10614 + sphinx-11510 information-gap). Batch 2 adds four
  undiagnosed misses (astropy-14369, astropy-7336, django-11239,
  sphinx-7748) and **three malformed-argument protocol deaths**
  (django-11211, sympy-13974 ran on but died at the end;
  scikit-learn-14141 died at 574 events with an empty patch — the
  "incomplete" row). 3,889 model requests, 139.7M prompt tokens,
  96.9% cache hit, 1.79M output, ~$2.1 combined. The protocol deaths
  are exactly the failure class this recovery addresses; the three
  affected instances are the validation set for it.

## 2026-10-22 — Provider cache hits: append-only todo projection, cache-usage reporting

Audited the request path against DeepSeek's disk context cache (the
cost lever on long agentic sweeps: their own agent rides full-prefix
hits of request N on request N+1). The kernel's §8.1.1 prefix
invariants were already cache-ideal — static system prompt, append-only
history, deterministic tool order, no silent compaction — and DeepSeek
caching needs zero client work (no `cache_control` equivalents). Three
changes close the gaps found:

- **Todo blocks now project append-only.** Projection previously kept
  only the newest `## todo (kernel)` block, eliding superseded ones
  mid-history — every todo update rewrote the prefix at the elision
  point and forfeited provider cache hits from there to the tail.
  Superseded blocks now project like any other user item; the newest
  stays authoritative by recency. Every earlier request is a
  byte-identical prefix of every later one, unconditionally.
- **`--provider custom` parses `prompt_cache_hit_tokens`.** DeepSeek-
  family gateways report cache splits as a flat usage key; the adapter
  now lifts it into `cached_input_tokens` (OpenAI's nested
  `prompt_tokens_details.cached_tokens` stays the wire fallback), so
  hit rates are visible for any dialect that reports them.
- **Sweeps report cache economics.** `run_usage()` sums
  `model_completed` usage from each run's event stream into a
  `RunUsage` (input/cached/output tokens, request count, hit rate);
  sweep report rows carry it as `usage` and the sweep prints a closing
  cache summary line. Provider choice note: prefer
  `--provider deepseek` over `--provider custom` for DeepSeek proper —
  the dedicated adapter knows the 1M-token window (custom falls back
  to 128K on their id-only model listing), sends the thinking-mode
  contract fields, and classifies 402/429 precisely.

- **Second measurement (2026-10-22, 25 instances — 5 each from astropy,
  django, sympy, scikit-learn, sphinx — deepseek-flash via
  `--provider deepseek`, prompt v2, max-turns 100, jobs 2): 23/25
  resolved (92%), 0 infrastructure failures, 0 empty patches, 0
  timeouts.** Misses: sphinx-10614 (under-sized patch) and
  sympy-11618. The cache accounting over the same sweep: 929 model
  requests, 31.8M prompt tokens, 30.8M served from cache (96.9% hit
  rate), 419K output — total API cost under $1, ~2.5h wall clock.
  Artifacts: `swebench-sweep-deepseek-flash.json` (per-run usage) and
  the scorer's `deepseek-flash.loom-deepseek-flash-1.json` report.
  Not comparable to the 3/5 nano-gateway number: different model,
  different provider budget (1M window, no rate-limit retries burned).
- Prompt v3 after diagnosing both v2 misses as process failures: a
  **reproduce-and-verify rule** (minimal repro script — the issue's own
  example when it has one — that fails with a nonzero exit while the
  bug is present, rerun after the fix and checked against the issue's
  stated expected values) and a **scope-minimality rule** (no new
  restrictions, errors on previously working inputs, API changes, or
  renames unless the issue asks; unmentioned behavior must keep
  working). Root causes: sympy-11618 had the agent forbid what the
  issue asked to fix (its own `ValueError` failing a test whose
  `sqrt(5)` expectation was in the prompt verbatim), and sphinx-10614
  had it reinvent the fix as path normalization, leaving the
  intersphinx external-reference path unexercised. Both rules mirror
  the field-standard prompts (SWE-agent's always-replicate-first tip,
  the standard harness's minimal-changes-to-non-tests step) and
  MarsCode's measured reproduce-loop gap (38.1% vs 32.4% static,
  arXiv 2409.00899). Prompt change ⇒ new baseline; the 23/25 v2
  number is not comparable.
- **Third measurement (2026-10-22, 50 instances — 10 each from astropy,
  django, sympy, scikit-learn, sphinx — deepseek-flash, prompt v3,
  max-turns 100, jobs 2): 47/50 resolved (94%), 0 infrastructure
  failures, 0 empty patches.** The old-25 subset went 24/25: the
  reproduce-and-verify rule flipped sympy-11618 (resolved), with zero
  regressions among v2's 23; sphinx-10614 misses again — its
  intersphinx hidden-scenario gap is the case a general rule cannot
  force. New-25 subset: 23/25, missing astropy-13977 (hit the 100-turn
  cap mid-exploration) and sphinx-11510. Cache accounting: 2,034 model
  requests, 74.6M prompt tokens, 72.1M served from cache (96.7% hit
  rate), 936K output — total API cost ~$1.2. Artifacts under
  `target/eval-dsflash-v3/swebench/` (predictions, sweep JSON with
  per-run usage, scorer report, harness logs).

## 2026-10-21 — Evaluation: SWE-bench Verified in container isolation; local eval removed

Loom now measures against **SWE-bench Verified** (the 500-instance
human-validated split) and nothing else. The in-house evaluation suite —
the 34-task corpus with its bugfix/outcome gates, replay machinery,
`eval_live`, the edit bench, the live provider benches, and
`multiswe-import` — is deleted: every number it produced was comparable
only to Loom itself, and its host-side runs mutated the machine they ran
on. The measurement contract is now: real repositories, official
testbed containers, official grading.

- The agent runs **inside the official per-instance testbed image**
  (`sweb.eval.x86_64.<instance_id>`, built locally on arm64 via
  `swebench images build SWE-bench/swe-bench-tasks --dataset verified -i <id>`). The host
  only orchestrates: it mounts the Linux `loom` binary, the prompt,
  and an output directory, and forwards the provider API key as an
  environment variable. Nothing else on the host is touched.
- Each container runs `loom run --json --no-save` against `/testbed`
  (the repository at `base_commit`, test patch unapplied), then
  extracts `patch.diff` with `git add -A && git diff --cached` — the
  patch is captured even when the run fails or times out.
- Grading belongs to the official harness:
  `swebench eval verified -p predictions.jsonl --run-id <id>
  -j 4`. Resolved rate from that command is the
  headline; the sweep JSON and run reports are diagnostics.
- `swebench-run` (the new loom-eval binary) selects instances
  (explicit ids must resolve; repo filter; `--max` cap), fetches and
  500-row-cross-checks the dataset once into a cache, runs
  N runs per instance, and writes per-run predictions JSONL — one row
  per instance, never duplicates — plus `swebench-sweep-<model>.json`
  with per-run exits, patch sizes, and run reports.
- `--build-loom` cross-builds the Linux binary inside docker
  static musl build inside docker (`rust:1`, `x86_64-unknown-linux-musl`
  — testbeds' older glibc rejects gnu-linked binaries); no host
  toolchain changes.
- Missing testbed images are pulled automatically from the swebench
  Docker Hub prebuilts (the scorer's own dunder-rewritten lookup
  names) and retagged to the local tags — pulled images are
  scoring-ready with no separate alias step, pulls serialize across
  `--jobs` workers, and a failed pull skips its instance with the
  manual build command instead of aborting the sweep. Pulls pin
  `--platform linux/amd64` — the Hub prebuilts are x86_64-only, so a
  bare pull on an arm64 host requests the wrong manifest and fails
  (found on Apple Silicon mid-sweep). Local
  `swebench images build` becomes the offline fallback (`--no-pull`);
  building images up front was the OOM-prone step this removes.
- First measurement (2026-10-21, 5 astropy instances, Laguna S 2.1
  via the nano gateway): **3/5 resolved, 0 infra failures**. The two
  misses drove prompt v2 + a turn-budget bump (`--max-turns` default
  60 → 100): the task prompt now tells the agent to start editing once
  it has a hypothesis (one run spent all 60 turns exploring, no edit),
  to run the repo's existing tests over the files it touched (one run
  broke an exact-string assertion a base test already covered), and to
  delete scratch/repro scripts before finishing; the closing line now
  says to finish rather than wait for input. Prompt changes start a new
  baseline — v1 history stays in the sweep reports.
- Removed with the suite: `crates/loom-eval/src/{eval.rs, benchmark.rs,
  editbench.rs, bin/multiswe_import.rs}`, `scripts/bench-report.py`,
  and the 3.5 GB `tests/eval-tasks` corpus. Historical baselines stay
  in this log as history; they are not comparable to SWE-bench
  numbers.

## 2026-10-20 — Roadmap: Harness² input (arXiv 2610.14224)

Compared google-research/harness2 (recursive agent harnessing:
Propose–Probe–Compose over 8 editable harness components, model-edited
per task) with Loom's approach and folded the transferable parts into
`docs/roadmap.md`:

- Item 1 gains **paired same-task contrast reporting** — per-task
  win/loss/tie and turns/tokens/cost deltas between arms on the same
  seed and snapshot, next to suite medians; zero new runs, kills the
  task-variance noise floor (B9: 6–40 turns).
- Item 20 gains the compose-then-reprobe search shape (combine
  independently-winning config edits and re-probe — edits interact),
  the invariant/domain lesson split with landing zones (defaults vs
  task-class profiles), and the evidence+expiry adoption gate for
  lessons. Online model-edited harnesses deliberately rejected —
  breaks the deterministic-controller principle.
- Item 24 gains the all-rollouts-fail fallback (deterministic pick by
  fewest trace failure-mode markers from the `micro` taxonomy) and
  harness-knob variation (facts verbosity, todo granularity) as the
  rollout diversifier.

## 2026-10-20 — Custom provider: any OpenAI-compatible endpoint

`--provider custom` connects Loom to any endpoint that speaks the OpenAI
chat wire. The user supplies three things: `--base-url` (the chat API base
URL, mandatory), `--models-url` (the model-catalog URL, default
`{--base-url}/models`), and an API key (`loom auth login custom` or
`CUSTOM_API_KEY`).

- The adapter rides the shared `WireEndpoint` driver and sends the plain
  OpenAI request shape — no dialect fields — so nothing vendor-specific
  can trip a gateway that only implements the documented protocol.
- The catalog reader is schema-tolerant: `{data: [...]}`,
  `{models: [...]}`, or a bare array, with field sniffing for context
  windows (`context_length`, `context_window`, `max_model_len`,
  `max_input_tokens`, ...), output caps (`max_completion_tokens`,
  `max_output_tokens`, `top_provider.max_completion_tokens`,
  `max_tokens`), tool/parallel/reasoning support
  (`supported_parameters` entries or `supports_*` booleans), and
  number-or-string pricing. An id the catalog does not list fails loudly
  (typo protection); omitted metadata resolves to safe defaults —
  131,072-token context (clears the 64K pruning floor), tools on,
  parallel and reasoning off, no output cap.
- The catalog caches beside `loom.db` (`custom-models.json`) keyed to
  the models URL: fresh for 24h, stale-cache fallback only when the URL
  matches, so switching gateways never serves another endpoint's model
  list. A fetch failure with no usable cache is fatal — there is no
  built-in table to fall back to.
- Conventions that cost nothing to honor are honored: `usage.cost` in
  gateway-style reports surfaces as provider-reported cost, a
  `finish_reason` of `error` (OpenRouter-format proxies) maps to a
  retryable server failure, and status classification follows the
  shared OpenAI-family error model including context-overflow bodies.
- Missing `--base-url` fails the open with a pointed error
  (`EngineError::MissingBaseUrl`); models advertised below the 64K
  pruning floor are rejected at open as usual.
- Wiremock-verified in `tests/custom_wiremock.rs` (6 tests: catalog
  fetch with bearer auth, rejection mapping, happy-path SSE round trip
  with cost, plain-shape request body, 429 classification, capability
  defaults and typo protection) plus unit tests in `custom.rs`,
  `provider.rs`, `catalog.rs`, and `args.rs`.

## 2026-10-18 — Groq adapter: hosted inference over the shared wire

`--provider groq` runs Groq's three agentic deployments against the same shared
OpenAI-compatible wire the other four adapters use. Added because the zero-cost
eval paths kept closing (NVIDIA NIM stopped answering completions on
2026-10-18) while the OpenRouter account has almost no balance left.

- `groq_model_capabilities` pins `openai/gpt-oss-120b` and
  `openai/gpt-oss-20b` (131,072 context, 65,536 max output, reasoning, tool
  calls, **no** parallel tool calls — live-probed, both serialize to one call per
  turn) and `qwen/qwen3.8-27b` (131,072 context, 16,384 max output, reasoning,
  tool calls, parallel calls confirmed live). Everything else is unknown, which
  includes the `llama-3.1-8b-instant` and `llama-3.3-70b-versatile` rows Groq
  decommissioned for free and developer tiers on 2026-08-16.
- **Two wire deviations, handled by dialect hooks rather than a forked driver.**
  Groq rejects an assistant message carrying `reasoning_content` (HTTP 400,
  `property 'reasoning_content' is unsupported`) and streams the same fragment
  under the plain key `reasoning`, so `WireEndpoint::reasoning_field` names the
  key once and both the request builder and the chunk accumulator honor it. And
  in-stream failures arrive on an `x_groq` envelope instead of the standard
  `error` key; the accumulator folds it into the same wire-error slot, so the
  failure class is identical either way. Status mapping adds Groq's two bespoke
  codes: 498 (flex tier at capacity, retryable overload) and 499 (caller
  cancelled, terminal).
- Reasoning depth rides the top-level `reasoning_effort` field. `gpt-oss`
  accepts only `low`/`medium`/`high` and 400s on `none` and `max`, so the
  adapter clamps — the same call GLM already makes for `none`.
- `GROQ_API_KEY` joins the provider env names, and `cost_usd` reports $0 for
  `groq` on the free plan, which is unbilled. That holds only while the key is
  free: a developer-plan key bills real money and the cost table has no Groq
  prices.
- Two measurement caveats before comparing numbers across providers: Groq
  rewrites `temperature: 0` to `1e-8` (not true greedy), and `gpt-oss` chunks
  carry a `delta.channel` key the accumulator ignores. Free plan is 30 rpm,
  1,000 requests/day, **8,000 tokens/min**, 200,000 tokens/day — tokens, not
  requests, are the binding ceiling, so `LOOM_EVAL_RPM` alone will not pace it.
- Wiremock-verified (10 tests in `tests/groq_wiremock.rs`) and live-probed
  against `api.groq.com/openai/v1` on a free-plan key: tool-call streaming,
  reasoning capture, effort clamping, the 400 on the shared reasoning key, the
  `x_groq` error envelope, and the 498/499 codes all observed directly.
- Three `#[ignore]`d live tests in `tests/groq_live.rs` keep that honest.
  They read `GROQ_API_KEY` from the environment (never committed) and
  `GROQ_LIVE_MODEL` (default `qwen/qwen3.8-27b`); the load-bearing one replays a
  server-issued tool-call id to prove the dialect fix holds against the real
  wire. All three passed on 2026-10-18.

## 2026-10-18 — The eval re-measures its own infrastructure losses

Excluding infrastructure from `pass_rate` (the previous entry) keeps the rate
honest but shrinks the sample: on the 2026-10-17 corpus, 23 of 115 attempts
(20%) were lost to the wire, the watchdog, or a teardown before the run could
stamp a reason. Every headline therefore reported a denominator nobody could
trust. The comment on `is_infra_run` promised "infra failures may be re-run"
and no code did it.

- `execute_run` is now the single per-run body of `eval_live`, driven by a
  `RunPlan`. Both the first sweep and the retry pass build the engine from it,
  so a repaired run is wired exactly like the run it replaces — same arm, same
  throttle, same watchdog. A retry that re-derived that wiring could silently
  differ, and the replacement would no longer be measuring the same thing.
- `retry_infra_runs` re-measures each infrastructure-lost slot
  `LOOM_EVAL_INFRA_RETRIES` times (default 1, `0` disables) and swaps the
  report in place, carrying a `retried_from` breadcrumb naming the reason it
  replaces. It reuses the original run number, so the retry overwrites the same
  record and session artifact.
- **Agent negatives are never retried.** `max_turns`, `budget_exhausted`, and
  `gate_failed` are the measurements; re-rolling them until they passed would
  grade the harness's luck rather than the agent's capability. Selection is
  `is_infra_run` itself, not a second copy of the predicate.
- A retry that comes back infrastructure means the endpoint is down. The run
  stays reported as infrastructure — the honest measurement of a broken
  provider rather than a hole in the sample — and the pass warns per run. The
  retry budget is per slot, not per sweep, so a dead provider costs one wasted
  request per slot rather than N.
- Three pins. `execute_run` reaches the network, so the tests target the pure
  seam: `infra_retry_slots` must pick exactly the `model_error` and
  `watchdog_timeout` runs and leave a `max_turns` run and every success alone;
  a fully measured sweep must yield no slots at all; and `infra_retries_from`
  must treat an unparseable value as the default rather than as `0`, since a
  typo silently disabling retries would leave the holes exactly where they
  were.

## 2026-10-18 — Pass rate counts verdicts, not graded crashes

The suite headline reported `pass_rate` 0.8932 = 92/103. Both numbers were
wrong, because `suite_headline` used two taxonomies in one function: the
`category` closure correctly routed a failed run to `model_error`/`unknown`
(so it counted as *infrastructure*), while the `gated` filter that builds the
pass-rate denominator selected on `gate` presence alone. `grade_gate` grades
the workspace no matter how a run ended, so a run that died mid-flight still
carried a `gate` and landed in the denominator — a 402, a dropped connection,
or a watchdog kill was scored as though the agent had tried and failed.

Measured over all 115 runs then on disk: 7 `model_error` runs were being
counted as *solves* because the grader happened to pass them (one awarded
`bug_fixed: true` on a run with `turns: None`), 4 more as agent failures, and
12 watchdog kills were dropped under an invented `unknown` label — the
watchdog report wrote `success`/`error`/`gate` but no `end_reason`, so
`unwrap_or("unknown")` manufactured it. The per-`models` tally carried the
identical bug, and that is roadmap item 1's headline comparison dimension.

- `end_reason`, `is_infra_run`, and `is_verdict_run` split the two
  populations. `is_infra_run` returns false immediately when `success` is
  true, because a successful run's absent `end_reason` is the normal shape,
  not `unknown`. The denominator is now verdict-bearing runs only.
- The watchdog report carries `end_reason: "watchdog_timeout"` (plus task,
  model, provider, tier), so a kill is attributable instead of anonymous.
- New visibility keys: `attempted_runs` at the suite level, and per-task
  `attempted` / `infra` in both the field and lab branches, so a task whose
  runs were all infrastructure stays visible.
- Corrected against the same corpus: `gated_runs` 103 → 92, `gated_solved`
  92 → 85, `pass_rate` 0.8932 → 0.9239, `infra_failures` 23, `agent_negatives` 7.
- Two pins. The pre-existing
  `suite_headline_separates_infra_failures_from_agent_negatives` used
  infrastructure runs with *no* `gate`, so it validated the category tally
  and never exercised the denominator at all — the blind spot. The new
  `suite_headline_excludes_graded_infra_failures_from_pass_rate` puts a graded
  crash in the denominator and asserts it is excluded;
  `suite_headline_treats_an_unlabeled_failure_as_infrastructure` pins the
  unlabeled case.

On a live run this is immediately legible: a single B3 run against OpenRouter
reported `attempted_runs: 1, gated_runs: 0, pass_rate: null,
infra_failures: 1, failure_categories: {model_error: 1}` — an HTTP 402
("requires more credits") shown as infrastructure rather than as an agent
negative.

## 2026-10-18 — The layering rules are now enforced, not just documented

`architecture.md` §1 claims dependencies "point strictly downward" and that
provider and tool specifics "cannot leak into the kernel by construction". No
test checked it. The only layering guard in the workspace pinned the binary to
the facade (`loom-cli/tests/facade.rs`, ADR-021); nothing watched the six
other crates, so adding a workspace dependency anywhere would have left the
suite green.

Cargo does catch one shape by accident — wiring the kernel to a crate that
already depends on it is a cycle, and the build fails. Three shapes it does
not: dev-dependency cycles (legal to cargo by design, still an inversion),
facade bypasses that are not cycles (`loom-eval` reaching `loom-engine`
directly resolves fine and quietly routes the harness around the public
surface every embedder uses), and silently dropped policy (removing
`unsafe_code = "forbid"` from the workspace lints fails no build at all).

`crates/loom-kernel/tests/workspace_boundary.rs` covers the whole graph:
kernel on no workspace crate, the three implementation crates on the kernel
alone, the composition root not reaching the facade above it, cli and eval on
the facade alone, and both halves of the unsafe policy (the root setting and
the kernel's opt-in — either alone would pass on a broken inheritance). All
six were verified to fail on a deliberately introduced violation.

## 2026-10-16 — NIM capability table pins Nemotron 3 Super

The eval corpus needs a provider route that is both fast and unfiltered,
and neither existing option qualified: NIM's GLM-5.3 deployments answer in
60–180 s per completion, and the OpenRouter account's content filter
rejects any request body containing a dotted-quad literal with HTTP 403,
which the kernel classifies as non-retryable `auth` — 72 of the 142
imported Multi-SWE-bench tasks carry such a literal in their sources.

`nvidia/nemotron-3-super-120b-a12b` measured ~2.4 s per call on NIM and
accepts IP literals plus Loom's injected `reasoning_effort`, but the
kernel fails any model missing from the provider's capability table
(`model X is unknown to the provider`), so the NIM table now pins it.

- `nvidia::model_capabilities` gains a Nemotron 3 Super row (1M context,
  tools, reasoning, 131,072-token output ceiling — NIM accepted a 200k
  request, so the cap is conservative). The row is not forced-thinking,
  so `effort_for` passes the requested effort through unchanged.
- `capability_table_current_models` and
  `non_forced_deployments_pass_every_effort_through` cover the new row.

## 2026-10-16 — Retry-After hint clamped to the backoff ceiling

The retry policy honoured a provider `Retry-After` hint verbatim, uncapped
by `max_backoff`. That let a throttling provider park a request past the
caller's entire budget: an eval sweep against a free tier stalled in
30-minute watchdog holes (`LOOM_EVAL_RUN_TIMEOUT_SECS`), writing empty
records, because a single oversized hint outlasted the run timeout. The
hint is still used unjittered — the server is telling us when to come
back — but it is now clamped to the policy's backoff ceiling.

- `RetryPolicy::delay` returns `retry_after.min(max_backoff)` instead of
  the raw hint; the computed backoff path is unchanged.
- New test `retry_after_is_clamped_to_max_backoff` pins the ceiling; the
  existing `retry_after_overrides_the_computed_backoff` still passes
  because a hint below the ceiling is honoured exactly.

## 2026-10-16 — A content stall is now a first-class failure

A streaming provider could park a request forever without producing a
single model event: keep-alive comments and empty `data:` heartbeats
arrive as body chunks, so they reset the byte-level idle window, but the
SSE decoder dispatches no event for them. An eval sweep hit exactly this
against a free tier — every stalled run burned the full 30-minute
watchdog (`LOOM_EVAL_RUN_TIMEOUT_SECS`) and wrote an empty record.

`TimeoutConfig` gains a fourth window, `stall` (default 120 s), and
`wire_stream` now measures it from the last *dispatched* SSE event:
whatever `idle` sees, a stream that only pings is dead. With
`max_attempts` four, a silent provider now fails as a retryable
transport error in minutes instead of being killed by the caller's
watchdog.

- `TimeoutConfig::stall` (default `120 s`); `TimeoutConfig` is a public
  struct with public fields, so external literal construction must add
  the field.
- `wire_stream`'s `State::Body` tracks `last_progress` and bounds each
  read by `min(idle, remaining_until_stall)`; expiry yields a retryable
  `ModelErrorKind::Transport`, "stall timeout: no SSE event within the
  configured window (keep-alive pings do not count as progress)".
- `ingest_chunk` now returns an `Ingested { saw_done, progressed }`, so
  only a dispatched data event resets the stall window.
- New test `keep_alive_only_stream_trips_the_stall_timeout` pins a
  keep-alive-only stream against the stall window; the idle window is
  deliberately smaller in it, proving the two are distinct.

## 2026-10-10 — Surfaced decisions: harness black boxes become events

Three under-the-hood decisions the harness made silently are now events
on the trace stream (event schema v8):

- `FastPathDeclined` — a fast-path attempt that fell through says why,
  coarsely: `no-intent-match` (no grammar matched) versus
  `intent-{kind}-unsolved` (matched, but a guard or the offline verifier
  said no). Emitted after the task's terminal events; the workspace was
  untouched either way.
- `CapabilitiesResolved` — once per engine, which authority fixed the
  configured model's capabilities: a catalog row, a provider table, or
  (under replay) the recording itself. A silent table fallback after a
  failed catalog fetch is exactly the kind of quiet substitution this
  exists to expose.
- `HarnessNotice` — per-command deviations reported out of the tools
  layer, deduped per batch: a command that ran unconfined
  (`sandbox.passthrough` — policy opt-out or a platform without a
  wrapper) and a stream abandoned to an escaped pipe-holder
  (`stream.truncated`).

All three ride the existing serde envelope (snake_case tags, additive
fields), the CLI prints them as a `decisions:` line in `loom stats`,
and `trace_stats` aggregates them per task and per report. Consumers
must tolerate unknown notice categories — categories are stable
strings, not a closed enum.

## 2026-10-10 — Leaked-descendant pipe hold no longer hangs collection

A command that leaks a background process (a test suite spawning `sleep`,
then exiting itself) left the harness waiting forever: the descendant
inherited the output-pipe write-ends, so EOF never arrived after the direct
child exited. `run_bounded` — the one execution path behind `run_command`,
`verify`, `fusion`, and the fast paths — now waits on the direct child
first, gives the stream readers a 2s grace window, reaps the whole process
group if the pipes are still held (the group belongs to the command), and
after one final bounded wait returns any still-held stream truncated with
an explicit marker. Never a hang; the exit status always reaches the
model; a reaped group yields the stream whole. Two tests cover both paths
(group-reaped holder, `setsid`-escaped holder); tools suite 202.

## 2026-10-10 — Dependency-update fast paths, ecosystem routing, dynamic models

Three changes land together because they close the same audit: the
fast-path seam's second slice, format routing by ecosystem, and the
end of hardcoded model knowledge in the frontends.

**Dependency updates (fast-path slice 2).** `update/bump <crate> to
<version>` now solves with zero model invocations on Cargo projects:
the analyzer parses the intent, `edit_manifest` rewrites only
`[dependencies]`/`[dev-dependencies]`/`[build-dependencies]` entries
of the exact simple shape `name = "x.y.z"` (inline tables, dotted
keys, `.workspace` entries decline; indent and final newline
preserved), and the result must verify with `cargo metadata
--no-deps --offline` before it sticks — otherwise the snapshot
restores and the agent loop takes over, byte-identical. Ecosystem
routing: format intents name their toolchain (`cargo fmt` vs `gofmt`
phrasing), routed via `detect_ecosystem`; Go verifies with `gofmt -l`
+ `go build ./...`. npm/Python/Make formats decline — no
deterministic offline verifier for the edit class — and non-Cargo
dependency bumps decline the same way, by design. A new lab fixture
(FPATH4, ungated until the running campaign closes) measures the
dependency lever; engine and tools tests grew to cover the grammar,
manifest rewrite, and zero-request e2e solve.

**No hardcoded models.** Model capabilities and pricing are now
data, resolved at open: `Engine::open_async_with` fetches the
OpenRouter catalog for *every* provider (with the OpenRouter
credential; OpenRouter failures propagate, others fall back to
built-in tables — catalog wins when both know the model). Replay
tests derive capabilities from the recording itself (window floored
at 8× the largest serialized request; tool/parallel/reasoning flags
from the transcript) instead of any provider table. Pricing returns
`Option<f64>` — provider-reported when present, price table or free
tier when known, `unpriced` (never a panic) otherwise — and report
JSONs now carry a `cost_source` field. Replay got honest about mixed
dirs: recordings parse as `<task>-<model>-<run>` (longest task-id
prefix, so `EXT-` ids replay again), 429-era empty shells are
skipped, and failed-run recordings replay to their same failure —
fidelity is the verbatim transcript and turn counts, not success.

**Required flags.** `loom run` no longer defaults `--provider
deepseek --model deepseek-flash`: both are required, as are the
provider arguments to `auth login|switch|logout`. Loom picks no
provider for you; examples now say `--provider nvidia --model
z-ai/glm-5.3-flash`.

## 2026-10-10 — Global AGENTS.md support

The harness already read project-level `AGENTS.md`/`CLAUDE.md` through
the facts scan; the user's standing instructions had no home. `loom run`
now resolves a config directory (`$LOOM_CONFIG_DIR` → `$XDG_CONFIG_HOME/
loom` → `~/.config/loom`) and, when it holds an `AGENTS.md`, composes it
into the system prompt once at startup — appended as a final
`## Global instructions (<resolved path>)` section after the built-in
instruction or an explicit `--system-prompt`. The file is bounded at
10 KiB (char-boundary-aware truncation with a byte-count marker),
a missing file is a clean no-op, and `--no-global-instructions` opts
out for one run. Loading lives entirely in the CLI frontend: the engine
never reads the environment (ADR-008), so embedders and the eval
harness are unaffected by any machine's global file; project-level
`AGENTS.md` remains a facts-scan concern (§5.2) and needs no CLI
involvement. 13 CLI tests (+8 instructions module: missing/unreadable/
verbatim/capped/multibyte boundary/merge identity/merge section;
+2 args parsing: flag default and opt-out; +3 load-global path cases).

## 2026-10-10 — Linux gaps: sandbox preflight, error mapping, headless keyring

Two Linux failures that read as Loom bugs but are host policy now fail
at setup with actionable fixes. First, the sandbox preflight:
`loom run` executes the same bwrap smoke command CI uses (pid/net
namespace + ro-bind /usr + tmpfs /tmp) before the task starts —
`loom_core::tools::sandbox::preflight()`, a no-op on macOS — so an
Ubuntu 24.04+ host denying unprivileged user namespaces
(`kernel.apparmor_restrict_unprivileged_userns=1`) fails once at setup
instead of failing every `run_command`/`verify` mid-task with a bare
`bwrap: setting up uid map: Permission denied`. Escape hatch:
`LOOM_SKIP_SANDBOX_PREFLIGHT=1`. Any failed command whose stderr
carries a `bwrap:` setup signature also gets a remediation block
appended (AppArmor per-binary `userns` profile → `bubblewrap-suid` →
host-wide sysctl, plus container seccomp flags and the
`.loom/commands.toml` `sandbox = false` opt-out); ordinary command
failures are never annotated. `docs/linux-sandbox.md` carries the
distro matrix, the AppArmor profile stanza for the loom binary, and
both escape hatches. Second, headless credential storage: loom-engine
now links `keyring-core` with explicit stores instead of the all-in
`keyring` crate — macOS uses the Keychain directly; Linux starts on
the Secret Service (persistent, needs session D-Bus) and falls back
once, on a platform/storage failure, to the kernel keyutils store
(always present, headless-safe, in-memory), after which resolution
falls through to the environment names as designed (§18.3) and
`loom auth login` still works. Five new tests (preflight no-op probe,
AppArmor/seccomp/generic bwrap remediation classification, ordinary
failures left unannotated); workspace suite green at 745 passing.

## 2026-10-10 — Assistant-text elision and LLM handoff (roadmap item 12 complete)

Aged assistant text was the final unpruned bucket, and the last-resort
LLM handoff existed only as a roadmap line. Both shipped, in evidence
order. First, deterministic elision (CliffCompaction's truncation beat
summarization, arXiv 2609.26779): outside the protected tail, assistant
text older than `elide_assistant_text` turns (default 8) exceeding
`elide_assistant_chars` (default 400) keeps its first 200 chars plus a
` [pruned N chars]` marker. The signature is a constant — config gates
selection only — and idempotent, so rescue-baked and frozen re-applied
views cannot double-elide; elisions freeze into the same
`PruneCheckpoint` behind the same 20K-reclaim gate (additive serde
defaults, old checkpoints replay unchanged). Second, the LLM handoff
itself: when the pruned view still overruns the budget, the loop builds
a goal-directed digest (task, session brief, recent assistant messages,
recent failed tool results, touched files) and makes exactly one
provider call — no tools, 1024-token cap, plain-text end-turn responses
only (anything else fails closed) — then freezes a checkpoint whose
projection is a *view*: session brief, the handoff summary as a fresh
user item, and the transcript tail. Ordinal-keyed elisions skip the
view (it renumbers ordinals); call-id elisions still apply. One handoff
per task — a second overrun is a hard error — and the checkpoint
re-freezes byte-stably. Observable as `ContextHandoff { turn, chars }`
(event schema v6, additive). `AgentConfig::handoff_compaction` (default
on) gates it; the engine's bare arm disables it with loop shaping, so
the A/B arms stay honest. 758 tests (+9 pruning: elide_text shape and
idempotence and multibyte boundary, window-gated selection, protected
tail, frozen re-apply, handoff view construction, call-id-only frozen
elisions in view, serde defaults; +3 agent-loop: budget-overrun falls
through to handoff with billed usage and event, disabled propagates
`BudgetExceeded`, guard rejects tool-call responses).

## 2026-10-10 — Fast paths: zero-invocation solves (roadmap item 3)

The cheapest model call is the one the harness never makes. The engine
now runs a deterministic analyzer (`loom-tools/src/fastpath.rs`)
*before* the agent loop on every task: rename
(`rename X to Y`), constant change (`change/set CONST from/to LIT`),
and format (`run rustfmt…`, 15 phrase variants) intents, parsed by
anchored grammars with exact-case identifiers and keyword-reject lists —
never a fuzzy guess. A hit is only a proposal: whole-workspace guard
checks (1–500 whole-word occurrences for renames, zero collisions with
the target identifier, exactly one `const` site, from-value match,
CRLF declined), a byte snapshot of every file about to change, apply,
then verification through the same policy-gated sandbox as `run`
(`cargo fmt --check` + `cargo check`). Any failure restores the
snapshot and the instruction falls through to the agent loop — the
never-worse contract: on every decline/revert path the workspace is
byte-identical to before. A hit is booked by the kernel as a
zero-request solve: `Agent::record_fast_path` persists the user item,
emits `FastPathHit { kind, files_changed }` (event schema v7,
additive), books an assistant item carrying the note, and completes
the task with all-zero counters (turns, model requests, tokens, tool
calls). `EngineOverrides::fast_paths` (default on) gates the seam and
the bare arm disables it with loop shaping. The eval suite grew the
FPATH slice — FPATH1 (constant, tier s), FPATH2 (cross-file rename,
tier s), FPATH3 (exact-file format gate, tier s) — gated like any
other task, grammars general rather than task-shaped, so fast-path
coverage is measured, not assumed. 802 tests (+8 analyzer: grammar
accept/reject, word-bounded replace, literal round-trip, const-site
detection; +1 kernel zero-request bookkeeping; +4 engine: rename
solved with zero model requests, unmatched falls through, override
disables; +3 offline eval task proofs; +189→189 tools suite steady).

## 2026-10-10 — The eval suite learns to measure the harness (roadmap item 1)

The suite graded outcomes well and harness value not at all: every
field task was a single-fault miniature (≤251 LOC, ≤6 files, largest
file 129 lines), nothing crossed the pruning floor, and no baseline
existed to credit the levers against. Five recommendations shipped:

- **Scale-tier corpus** — NAV1 (many-reads: 45-module units crate,
  fault in one constant among hundreds), BIG1 (large-file: 614-line
  lib.rs, 52 utilities), MULTI1 (cross-file: five of twelve widget
  schema constants drifted; the fix necessarily touches five files),
  LONG1 (heavy, long-horizon: ten-chapter interpreter spec + stubbed
  evaluator — the only in-house task whose final request crosses the
  64K-pruning floor, so pruning/checkpoints finally fire in eval).
- **Bare-loop arm** — `LOOM_EVAL_BARE=1` runs the same suite on the
  basic-harness baseline (no facts, no pruning, no completion-gate or
  failure-ledger feedback, primitive five-tool registry; plain
  append-only compiler). Engine seam: `EngineOverrides::bare_loop()`
  + `Agent::with_loop_shaping(false)`; artifacts suffixed `-bare` so
  both arms coexist. The Scaffold-Effect numbers (harness moves
  tokens-per-solved up to 40× at flat pass rates) are only measurable
  against exactly this baseline.
- **Efficiency headline** — the suite economics block gains the
  SWE-Effi / Scaffold-Effect metrics: `tokens_per_solved` (billed
  input+output amortized per solved gated run), the
  `expensive_failure_ratio` (share of spend on unresolved runs —
  failures burn multiples of successes in field data), the
  `failure_categories` vector (`end_reason` counts + `gate_failed`),
  and `idle_turns` / `idle_turn_rate` (the no-tool-call assistant
  turn tax), plus per-task `no_tool_turns` on every run report.
- **Difficulty tiers** — every field task carries an `s`/`m`/`l`/`xl`
  human-time tier; the headline reports pass rate per tier, because a
  blended rate hides the tier cliff (84.7 % → 33.1 % easy → hard in
  field data). B-tasks backfilled.
- **Editor bench** — `editbench`, a deterministic token-free
  `edit_file` micro-bench (PR-Edit's finding: editor competence
  correlates r=0.98 with downstream resolve): unique-anchor apply
  across 40/240/1200/3000-line buckets, ambiguity refusal, batch
  atomicity, cross-file batches, whitespace repair, unicode
  byte-exactness, oversize cap. Report:
  `target/eval/report-editbench.json`; runs on every commit.
- **Polyglot editor bench** — the same bench grew nine
  language-shaped families: Python indentation blocks, JSON escaped
  quotes (parse-verified), YAML/TOML indent-and-table edits, JS
  template literals, shell quoting, a two-part CRLF case (a `\r\n`
  anchor applies; a bare-`\n` anchor must NOT match a CRLF file — no
  cross-ending fuzzy match), extension-less Makefiles, and one batch
  touching `.py/.js/.sh/.json/.yaml/.toml` atomically. Shipped with
  **POLY1**, an agent-level mixed-language outcome task (eight fixes
  across shell/Python/JS/YAML/TOML/JSON/Make/CRLF text; gate is
  contains-needles, `tests_green: null` — no cargo test, non-Rust
  workspaces fully supported), so polyglot editing is measured at
  both the editor and the agent level. The breadth sweep extends
  both layers to every mainstream family: twelve more editor-bench
  families (Go tabs, C `snprintf`, Java `equals`, C# coalescing,
  Ruby heredocs, PHP interpolation, TypeScript annotations, Kotlin
  elvis, Swift `guard let`, Postgres `$$` bodies, MySQL backticks,
  zsh/fish/PowerShell dialects) and three gated tasks — SHELL1
  (bash/zsh/fish/PowerShell, one real defect per dialect), DB1
  (SQLite/Postgres/MySQL/Mongo/Redis artifacts; no engines run —
  gates check the files), LANG1 (Go/Java/C/C#/Ruby/PHP/TypeScript/
  Kotlin/Swift, one idiomatic defect each).
- **Hard-gate preset** — `LOOM_EVAL_TASKS=hard-gate` expands to every
  gated task (heavies included, labs never). The preset is derived,
  not enumerated: a new gated task joins the release gate by
  existing, so nothing can be silently excluded (anti-benchmaxxing).
  Split campaigns merge without re-spend: `eval_suite_union`
  (`--ignored`, no tokens) rebuilds a suite headline from the
  per-task reports already on disk (`-union.json`), and in hard-gate
  scope a missing report is a loud failure, not a silent skip.
- **External anchor** — `cargo run -p loom-eval --bin multiswe-import`
  bridges Multi-SWE-bench JSONL into `EXT-*` heavy tasks (clone at
  `base_commit`, apply the test patch, gate on the instance's own
  F2P/P2P, protect the test files), so an external comparability
  slice is one command away; the offline proofs validate imported
  seeds like any other task. Five Rust instances imported and
  seed-validated (bytes ×2, rayon, clap, tracing); darwin-invalid
  candidates (ripgrep, fd — upstream `#[cfg]`-guards macOS out of
  their own p2p tests) dropped with reasons, never edited. Published
  anchors for comparison live in `docs/benchmarks/published-anchors.md`.

## 2026-10-10 — Provider-gated reasoning elision (roadmap item 12)

Assistant reasoning traces were the last bucket stacking verbatim
every turn — replaying them byte-exact is a provider contract once
tools are involved (ADR-006), so the pruning compiler never touched
them. Elision is now possible and provider-gated: with
`PruneConfig::elide_reasoning` set (default `None`), reasoning traces
outside the protected tail and older than the window drop from the
projection (`reasoning = None` — a reasoning slot is either the
provider's verbatim trace or absent, never paraphrased), freezing into
the same `PruneCheckpoint` behind the same 20K-reclaim gate. The
engine's provider gate turns it on only where omission is provably
safe: GLM (dropping old traces forfeits only the Preserved-Thinking
cache benefit for those turns) and Anthropic (its wire never forwards
reasoning on replay, so the elision changes nothing on the wire).
DeepSeek and the other OpenAI-vocabulary backends stay off — a
tool-bearing request whose prior assistant turns lack
`reasoning_content` fails with HTTP 400 (live-verified). Ordinals skip
`ContentFilter`-stopped turns so frozen keys always match what the
projection contains. 706 tests (+5 pruning: elide-when-enabled,
off-by-default, filtered-turn ordinal alignment, frozen re-apply,
attribution-once; +1 engine provider gate).

## 2026-10-10 — Deterministic history elision (roadmap item 12)

Tool results were the only bucket the pruning compiler ever shrank;
tool-call arguments and superseded user items stacked verbatim forever
— together the 28%-of-tokens bucket CliffCompaction (arXiv 2609.26779)
measures on terminal workloads. The pruning decorator now elides them
deterministically, zero LLM calls: outside the protected tail, arguments
older than `elide_turns` (default 8) collapse to signatures — strings
over `elide_arg_chars` (default 160 chars) become `[pruned N chars]`
while short identifying fields like paths survive for re-run recovery —
and a user item superseded by a later one ages out into a one-line stub.
The session brief (ordinal 0) and the *last* user item — the live
task's instructions under follow-up tasks — are exempt by construction,
so continuation sessions never lose their brief. Elisions freeze into
the existing `PruneCheckpoint` (verbatim argument bodies, so re-apply is
byte-stable regardless of config drift) behind the same 20K-reclaim
gate: one prefix-cache miss per freeze, zero while parked. Assistant
text and reasoning remain untouched; the LLM handoff stays the last
resort for non-prunable overflow. 700 tests (+6 pruning: arg elision,
brief exemptions, long continuation, frozen re-apply, opt-out,
attribution-once).

## 2026-10-10 — Artifacts lifecycle (roadmap item 17)

Artifact bodies were immortal: written before the turn that references
them commits (ADR-012), they could only leak — an orphaned body was
harmless but permanent, and the item-3 filters tee more of them than
ever. `ArtifactStore` now carries `list` and `delete` (metadata-only
listing, oldest first; first-write times on both backends, so a
re-stored id keeps its original age). `artifact_gc` walks every stored
transcript for the live set, then deletes only orphans past the
backstop bounds — 30 days of age, then oldest-first until the store
fits 256 MiB; a referenced body is never deleted, whatever its age or
the store's size. The engine runs the pass at open, best-effort (a
failed scan skips the run entirely — an empty live set would treat
everything as an orphan). `loom stats` reports the store's lifecycle:
bodies, bytes, live/orphan split, and reclaimable bytes, always
store-wide. 694 tests (+8: kernel GC units, SQLite list/delete).

## 2026-10-10 — Command-aware output filters (roadmap item 3)

`run_command` now compacts well-shaped successful output per command:
git log (whole commit blocks), git diff, git status, ls/tree, grep,
and cargo test's passing-test runs each reduce at their own unit
boundaries with counted omission markers — never a byte cut mid-line.
Nothing is lost: reductions apply only when an artifact store is
attached, and the raw stream is teed there on both paths (the reduced
success stream and the failure-shaped evidence it replaced), each
with a refetch note mirroring the engine's spill note. Without a
store, output is raw, pre-filter behavior. New `reduce` module (10
unit tests) plus 4 store/tee round-trip tests — 686 tests total, all
green. The spec budget rose 6,150 → 6,250 B: run_command's
description now tells the model well-shaped output may arrive reduced
with an artifact refetch.

## 2026-10-09 — Complexity pass, eval batch: grade_gate's arms split

Tier-1 close-out (lizard CCN ≥ 15): `eval::grade_gate` 17 → 6. The
fixture-test run moved to `gate_tests` (with the spawn_blocking join
and its two error reports); the two gate kinds each got their grader —
`grade_bugfix` (fail_to_pass / pass_to_pass / protected-file ledger)
and `grade_outcome` (exact-files / contains / tests-green checks).
`grade_gate` itself is now the dispatch: which gate, whether tests are
needed, which grader. 672 tests unchanged. With this, every function
in the Tier-1 audit is under the threshold — 19 functions across five
commits, behavior-preserving throughout.

## 2026-10-09 — Complexity pass, cli batch: run's consumer wiring decomposes

The CLI adapter's `run` (lizard CCN 22 → 7) is now the process skeleton
alone: `spawn_consumers` builds the §11 fan-out (renderer thread always,
`--trace` writer thread when requested), `ctrl_c_ladder` is the two-stage
stop signal (pause between turns, then abort), `join_consumers` closes the
channels and collects the threads (handing back the trace writer), and
`finish_trace` maps the task outcome to the manifest's terminal shape and
finishes the best-effort export. 672 tests unchanged.

## 2026-10-09 — Complexity pass, tools batch: edit, confinement, and evidence hotspots decompose

Tier-1 (CCN ≥ 15) reductions across loom-tools, same treatment as the
kernel and providers batches: `edit_file::apply_edits` 26→13 and
`edit_file::call` 17→12 (load/resolve/replace-span/repair-probe/assemble
helpers — the fused edit+verify flow keeps its shape);
`policy::validate` 17→13 (`bare_name` predicate); `confinement::walk`
17→10 (`step_normal` carries the symlink machinery — lstat, existing
target canonicalisation, dangling-target recursion with the
`SYMLINK_LIMIT` bound; all 19 confinement security tests green);
`evidence::go_failures` 16→13 (`go_is_status`),
`evidence::pytest_failures` 17→14 (`pytest_summary_failures` fallback +
`pytest_is_body` predicate); `verify::render` 15→5 (`parse_evidence`
per-ecosystem dispatch + `push_raw_fallback`). Every extraction is
behavior-preserving; 672 tests unchanged.

## 2026-10-09 — Complexity pass, providers batch: the wire hotspots decompose

Tier 1 of the complexity audit (lizard CCN ≥ 15), provider batch. The
SSE driver's `step` split into named helpers — `send_request` (header
timeout vs builder-vs-transport mapping), `non_success_error` (status
classification with `Retry-After`), `sse_body` (the non-SSE 200
refusal), `eof_is_done` (the narrow unterminated-`[DONE]` tolerance),
and `ingest_chunk` (decode + parse + accumulate one body chunk) —
24 → 14. The OpenAI accumulator's `ingest`/`finalize` split into
`merge_tool_fragment`, `terminal_error` (the guard ladder), and
`normalized_stop` (the §5.1 table): 18 → 11 and 18 → 8. The Anthropic
assembler's `ingest` moved its fat arms into
`ingest_message_start`/`ingest_block_delta`/`ingest_message_delta`:
19 → 11. The Messages API driver now shares the wire driver's send
helpers (auth travels as a header so both protocols' wire bytes stay
their own): `step` 18 → 15. Wire parsers stay match-heavy by contract;
the goal was ≤ 15, not single digits.

## 2026-10-09 — Complexity pass, kernel batch: the hotspots decompose

Tier 1 of the cyclomatic-complexity audit (lizard, CCN ≥ 15) starts with
the kernel's five hottest functions, each decomposed into named,
documented helpers with zero behavior change (672 tests green):

- `pruning::decide` 38 → 1: the transcript scans live in
  `TranscriptFacts::collect`/`protected_from`, and each pruning pass
  (`dedupe_reads`, `supersede_reads`, `stub_stale_errors`,
  `age_out_large_reads`, `mask_aged_reads`) is a small function over a
  shared `DecisionPass`; `decide` is now the policy order, nothing else.
- `agent::run_turns` 33 → 25: budget derivation, the facts scan, turn
  compilation, and the completion gate's refusal half
  (`refuse_completion_once`) each moved out; what remains is the
  stop-reason dispatch itself.
- `agent::run_task` 20 → 6: the epilogue is `finalize_task`.
- `facts::render` 16 → 7: per-section renderers
  (`render_listed`, `render_instructions`, `render_git`).
- `agent::tools::execute_call` 15 → 10: the tool cache's read and write
  halves are `cached_result`/`cache_result`.

Also fixed a latent build bug: `loom-kernel` uses
`tokio::task::spawn_blocking` in library code but only declared the
`sync`/`time`/`macros` features — workspace-wide feature unification
masked it, so a lone `cargo build -p loom-kernel` failed. `rt` is now
declared.

## 2026-10-09 — Facade boundary guarded: loom-cli depends on loom-core alone

The ADR-021 rule is now enforced by the suite, not by review vigilance:
`crates/loom-cli/tests/facade.rs` fails `cargo test --workspace` the
moment `loom-cli` declares a direct dependency on any workspace crate
other than `loom-core` (dependencies, dev-dependencies, and
target-specific sections all covered), and also asserts the facade
dependency is present so the guard cannot pass vacuously. The
architecture doc's §9 closes with the boundary's inventory: the CLI
keeps presentation only (args, renderer, tracing/exit codes, auth
prompts, Ctrl-C mapping), and the cross-process story stays in-process
by design — with the versioned event stream, serializable
`StatusSnapshot`, and byte-stable trace formats documented as the seam
a future server would cut along.

## 2026-10-09 — loom-eval: the eval harness becomes a crate, driven by the engine (C1)

The eval harness moved out of `loom-cli`'s test directory into an eighth
workspace crate, `loom-eval`, and stopped hand-wiring an `Agent`: every
arm now opens the real `Engine`, so harness wiring cannot drift from
production composition. The enabler is a new overrides seam on the
engine — `Engine::open_with`/`open_async_with` take an
`EngineOverrides` (a prebuilt provider for offline replay, a provider
hook for recording, an optional registry and compiler; every `None`
keeps the production choice). The live arm resolves credentials through
the engine exactly like the CLI (keychain or env), warms the OpenRouter
catalog cache, and records through a hook that wraps whatever the
engine built; the replay arm injects the recorded script as the
provider. NVIDIA's free tier prices at $0 in the cost table, and the
pinned compiler now derives its estimator from the provider
(`estimator_for`) instead of hardcoding o200k. `loom-cli` lost its
last direct dev-dependencies beyond tempfile. One behavioral note:
runs now include the engine's `AwaitingInput` marker, so per-run event
tallies count one more event than recordings made before this change.

## 2026-10-09 — StatusRecorder: pollable progress snapshots (B5)

Frontends polling "where is this task right now?" no longer need to
reimplement event folding. `kernel::event::StatusRecorder` is a sink
that folds the stream a task already emits into a `StatusSnapshot`:
current turn, in-flight tools (correlated by call id, so concurrent
same-name calls stay distinct), the running model-request attempt,
task phase (idle/running/completed/failed/cancelled/paused), and the
idle session after `AwaitingInput` — the id a resume loop sends the
next input to. Clones share one snapshot: fan a clone out next to the
rendering sink (`FanoutSink::new().with(recorder.clone())`), poll the
retained handle. Pure in-memory tally — cannot drop, transparent to
`StrictSink`; one recorder tracks one task. Snapshots serialize, so a
GUI can shuttle them across a process boundary. No event-schema
change: the stream already carried everything.

## 2026-10-09 — TaskControl: two-granularity stopping (cancel vs pause)

`run_task` and `continue_session` now take a `TaskControl` instead of a
bare cancellation token. `cancel` keeps the old semantics — abort
mid-flight, drop the stream, fill unstarted tool calls — and the
session survives it: every committed item was persisted, so aborting a
call never loses the session. `pause` is the new graceful stop:
observed only at turn boundaries, it lets the in-flight turn (model
reply and tool batch) commit in full, then ends the task as
`TaskStatus::Paused` with `end_reason: "paused"` and a `TaskPaused`
event (event schema v5) — a pause is not a cancellation, and both the
status and the event stream say so. The CLI maps one Ctrl-C to pause
("stopping after the current turn") and a second to abort; either
exits 130 with the session resumable. `TaskControl::from(token)`
wraps an existing hard-stop token, which is how the eval harness's
strict sink keeps tripping the task on event loss.

## 2026-10-09 — Session continuation + the AwaitingInput event (B3)

First-class resume for the driving API: `Engine::continue_session(id,
input, …)` loads a persisted session and runs the next task on it,
returning the advanced `Session` and the task outcome together — a
failed or cancelled task still advances the session (input committed,
partial turns persisted), so only load errors are `Err`, with a new
`EngineError::SessionNotFound` for ids that do not resolve. This is
the core seam roadmap item 15's CLI resume builds on.

Every task end now emits `AwaitingInput` (event schema v4) naming the
idle session, right after the terminal event — the signal a
stream-only frontend (GUI/TUI resume loop, roadmap item 22) keys on
instead of polling. Emitted by the engine's driving layer only;
kernel-level drivers and the eval harness see no new events, and the
one-shot CLI renders nothing for it.

## 2026-10-09 — FanoutSink: multi-consumer event fan-out

`loom_core::kernel::event::FanoutSink` composes several event sinks into
one: every event fans out to each child, each consumer numbers its own
stream from zero, and a dropping child (closed channel) costs nothing but
its own events — siblings keep receiving and the task keeps running. The
fan-out's drop count sums the children, so the task-end `events_dropped`
report still catches a loss on any consumer. Chainable:
`FanoutSink::new().with(renderer).with(tracer)`; `with_shared` takes an
`Arc<dyn EventSink>` for callers that keep a handle to one child.

The CLI now uses it: `loom run` splits its single consumer thread into
two — the stdout renderer always, the NDJSON trace writer when
`--trace` is on — so a stalled disk can delay the trace without ever
delaying the terminal, and vice versa. This is the kernel-side shape
GUI/TUI frontends fan out on (punch-list item B1).

## 2026-10-09 — Catalog policy behind the engine; `Engine::open_async`; auth env-state helper

The OpenRouter catalog policy — fetch with the credential the provider
itself would use, cache beside the state database with a 24-hour TTL,
fall back to a stale cache when the network is unreachable — moved from
the CLI into `engine::catalog` (A5). `Engine::open_async` (B2) drives it
before the synchronous open when a config needs a catalog and does not
already carry one, so every frontend gets the sequencing identically
instead of re-implementing it around `Engine::open`; the CLI's `run`
dropped its runtime-dances and calls `open_async` like anyone else.

`auth::provider_env_state` (B6) computes which environment fallbacks
are live, next to `provider_env_names` where the names are declared;
`auth list` renders it instead of scanning the environment itself.
Tests: 653 (+2 — `open_async` credential ordering, env-state marking);
the four catalog-policy tests moved crates with the module.

## 2026-10-09 — Trace format + attribution move behind the engine

The trace export (`events.ndjson` / `manifest.json` / `transcript.json`)
and the `--trace` aggregation now live in `loom-engine` as
`engine::trace` and `engine::trace_stats`. The format is a data
contract: any frontend — CLI, TUI, GUI — that drives a task writes
byte-identical traces through `TraceWriter`, so any consumer can read
them back. The aggregation is pure (typed rows in, totals, JSON blocks,
and human-readable lines out; zero terminal I/O) and frontends decide
what to print — the CLI's stats command keeps only the rendering. The
trace file names are exported as the contract constants. Test counts
unchanged (651): the eight trace tests moved crates with the modules.

## 2026-10-09 — Facade completion: stats + data-dir policy behind loom-core

ADR-021 says a frontend depends on `loom-core` and nothing else; the CLI
still held two direct dependencies and two pieces of domain policy:

- `loom stats` opened the SQLite store and walked it itself. The data
  step — listing, id-substring filtering, and folding every session's
  transcript analytics into totals — is now
  `kernel::analytics::sessions_overview(store, filter)`, returning a
  typed `SessionsOverview`; the CLI renders it. The fold now carries
  `repairs` too (the CLI's old fold silently dropped them, so store-wide
  totals always reported zero).
- `loom-core` re-exports `loom-store`, so the CLI (and any future
  frontend) opens the durable store through the facade.
- The `LOOM_DATA_DIR` → `$XDG_DATA_HOME` → `~/.local/share/loom`
  resolution moved from the CLI to `loom_core::paths` as the suggested
  default every frontend may adopt — the engine still never reads the
  environment for the database location (ADR-008).

`loom-cli` now depends on `loom-core` alone.

## 2026-10-09 — NVIDIA live verification; DeepSeek V4 NIM rows end-of-life

First live run against NIM with a real free-tier key: a two-turn
session on `z-ai/glm-5.3` (read the repo README, answer its first
heading) completed with a tool call, streamed reasoning, and honest
accounting — 6,306 in / 2,624 cached / 17 out, wall 36.5 s. The same
run exercised the trace pipeline end to end: `--trace` wrote the task
directory, `loom stats --trace` read it back.

Live probing also showed the catalog moved: all three
`deepseek-ai/deepseek-v4-*` deployments return HTTP 410 (end-of-life
2026-08-07 / 2026-09-14) and are removed from the capability table —
unknown-model is the loud, correct answer for dead ids. The GLM-5.3
rows stay (one live-verified, one catalog-pinned); the non-forced
`reasoning_effort` pass-through keeps its wire and unit coverage with
the EOL'd ids as inert stand-ins for any future non-forced deployment.

## 2026-10-09 — loom stats --trace: attribution over exported traces (item 20.1, phase 3)

`loom stats --trace DIR` aggregates what `loom run --trace DIR` wrote:
each task directory's `manifest.json` contributes the provider's own
billed counts (input, output, cached, thinking, cache-write tokens,
turns, wall time), and each `events.ndjson` contributes its
`context_pruned` reports — per-trigger (window / age_mask / rescue) and
per-reason call attribution with estimated reclaimed tokens. Reports in
both human and `--json` form; corrupt manifests are counted and
skipped, not fatal. Reclaimed tokens are flagged as estimator-side
estimates; usage fields are the provider's counts. This closes item
20.1's attribution loop without server-side event persistence.

## 2026-10-09 — NVIDIA adapter: NIM hosted inference, free-tier eval path

`--provider nvidia` runs the five verified NIM deployments —
`z-ai/glm-5.3`, `z-ai/glm-5.3-flash`, `deepseek-ai/deepseek-v4-pro`,
`deepseek-ai/deepseek-v4-pro-0813`, `deepseek-ai/deepseek-v4-flash` —
over the shared OpenAI-compatible wire at `integrate.api.nvidia.com/v1`
(Bearer `NVIDIA_API_KEY` or `NIM_API_KEY`). Model ids keep their
`publisher/model` form. Reasoning depth is the top-level
`reasoning_effort` field: GLM-5.3 deployments force thinking on and
clamp an effort of "none" to `low`; DeepSeek V4 deployments pass `none`
through as real non-think mode. No `thinking` object is sent (that is
Z.ai first-party dialect) and no usage-dialect code is needed (NIM
uses the OpenAI-standard details shapes). NIM's chat template defaults
`clear_thinking` to false — preserved thinking — which the wire layer
already satisfies by replaying `reasoning_content` verbatim.

The free-trial tier needs no credit card, so this adapter is also the
standing zero-cost candidate for the funded-eval-model prerequisite
(roadmap item 1): GLM-5.3 and DeepSeek V4 Pro at 1M context, within
per-model rate limits. Verified by wiremock (8 integration tests +
6 unit tests; workspace now 643 passing, 13 live-API ignored), not
yet by a live run.

## 2026-10-09 — Prune attribution on the event stream (item 20.1, phase 2)

Event schema v3 adds `ContextPruned`: when a pruning pass freezes a new
checkpoint, the agent loop emits one event carrying the trigger arm —
`window`, `age_mask`, or `rescue` — plus per-call mechanism
(`duplicate_read` / `superseded_read` / `stale_error` / `aged_out` /
`turn_age`) and estimated reclaimed tokens. Turns that merely re-apply a
frozen checkpoint emit nothing, so summing `reclaimed_tokens` across
`ContextPruned` events (deduplicating by `call_id`) attributes savings
per mechanism from any `--trace` export. `CompiledContext` gains the
matching `prune_report`; the human renderer prints a one-line notice.
`loom stats` integration still needs events persisted server-side or
read from trace directories.

## 2026-10-09 — GLM adapter on Z.ai's metered API; usage dialects move to their adapters

`--provider glm` targets `api.z.ai/api/paas/v4` (never the Coding Plan
endpoint). The 5.3 family (glm-5.3, -flash, -flashx) forces thinking
on — `disabled` fails the request — so a configured effort of "none"
clamps to `low` instead of disabling; glm-5.2 accepts both. Requests
carry `clear_thinking: false` (Preserved Thinking): the wire layer
already replays assistant `reasoning_content` verbatim, which is that
mode's client obligation. Capability table pins the four 1M-context
ids; unknown ids fail loud. Engine/auth/estimator wired (ZAI_API_KEY
or Z_AI_API_KEY); verified by 8 wiremock tests, not live — no funded
key.

The shared OpenAI wire now carries only OpenAI-standard usage shapes:
`prompt_tokens_details.cached_tokens` and
`completion_tokens_details.reasoning_tokens` are generic, while
DeepSeek's `prompt_cache_hit_tokens` and OpenRouter's `cost` moved to
`dialect_usage` overrides in their own adapter files, threaded through
the finalize policy like every other provider opinion. GLM, whose
usage block sticks to the standard shapes, adds no dialect code.

## 2026-10-09 — Anthropic 5.5 wire behaviors: in-turn system messages, thinking/cache-write usage

No funded key, so the 5.5 behaviors are pinned by wiremock tests, not
live runs. Two changes make the adapter ready for a reasoning-effort
schedule (roadmap item 9):

* **In-turn system messages** — only leading system messages fold into
  the top-level `system` param. A system message that appears after the
  conversation starts stays in place as an in-turn `role: "system"`
  turn: the 5.5-era per-turn steering channel (an `output_config.effort`
  note) that applies to the next assistant turn without busting cache
  breakpoints. Hoisting it into the global param would have rewritten
  the cached prefix — the old fold-all behavior was a bug for this
  mechanism. Breakpoint placement still counts in-turn system messages
  as regular turns.
* **Usage attribution** — `Usage` gains `thinking_tokens` (the
  Anthropic `usage.output_tokens_details.thinking_tokens` /
  OpenAI `completion_tokens_details.reasoning_tokens` split of output
  tokens) and `cache_creation_input_tokens` (Anthropic cache writes,
  billed above base rate). The OpenAI-compatible wire maps
  `completion_tokens_details.reasoning_tokens`; the Anthropic assembler
  captures both fields from `message_start`/`message_delta`.

New tests: in-turn system round trip and breakpoint interaction,
5.5-style thinking stream with thinking/cache-write accounting, and the
OpenAI-wire reasoning-token mapping.

## 2026-10-09 — Trace export: `loom run --trace DIR` (item 20.1, phase 1)

One directory per task with three files: `events.ndjson` (the numbered
event stream exactly as the sink ordered it), `transcript.json`
(committed session items and task records), and `manifest.json`
(harness version, event schema version, run configuration, outcome with
a stable `end_reason` token, summary counters, and the final context
census). The export is best-effort: write failures are counted in the
manifest and warned on stderr, never mapped to a run outcome. Runs
without `--trace` are unchanged. Mechanism-level attribution (which
pruning decision saved which tokens) still needs prune-event variants
in `EventKind` — a schema v3 bump, kept as a follow-up. 598 tests.

## 2026-10-09 — Evidence refresh (web research) and architecture.md drift fixes

`docs/architecture.md` corrected against the code: §1 dependency table
(kernel depends on no workspace crate; engine also links tools), §2/§12
"no model-reachable shell" restated accurately (sandboxed shell is
model-reachable and confined; the unsandboxed `sh -c` is the
user-configured credential command only), §5.2 bootstrap facts, §5.3
injected per-provider estimators (o200k / Anthropic-scaled; kernel
keeps bytes÷3 default), §5.4 turn-age masking, §4 completion gate,
§6.2 `edit_file` batch/echo/trim-repair, §6.7 `unchanged since call`
stub, §9 `loom stats`, test count 594.

`(docs/roadmap.md` evidence base refreshed from the 2026 literature:
backlog preamble now cites Terminal-Bench 2.x same-model harness
spreads (13–24 points), the controlled harness-vs-model variance grid
(7.8×), and the 40× tokens-per-solved cost spread; item 1 names funded
eval-model candidates with pricing (GLM-5.3 metered, DeepSeek V4 Pro)
and sweep budget; item 2 carries the task-shape × model-tier nuance on
shell-vs-tools; item 9 records the Opus 5.5 adaptive-thinking mechanics
(effort steering, cache-bust rules, per-turn effort form); item 12
records Anthropic's native `compact_20260112` and the CliffCompaction /
AutoCompact results.

`README.md` rewritten against the current code: seven-crate table with
the kernel dependency invariant, three providers, iteration-2 status,
sandboxed shell and shipped-feature list. All 14 dangling
`research.md` references (a file that never existed in the repo) are
repointed or replaced with inline facts: the two harness warnings now
cite `docs/roadmap.md`, and the DeepSeek wire-format notes in
`loom-providers` cite their own live verification tests.

## 2026-10-09 — Roadmap: product vision merged with the evidence backlog

`docs/roadmap.md` now carries the restated goals (G1–G10, renumbered:
practical capability per model tier and workflow adaptation are new
G4/G5), core principles, and the nine-iteration sequence, with a table
mapping every backlog item to its iteration. Status corrected against the
code: crate dependency direction, sandboxed shell replacing the
cargo-only default, three providers, o200k/Anthropic estimators,
bootstrap facts, edit batches/echo/trim repair, completion gate,
turn-age masking, `loom stats`, 594 tests. Item 9's revisit trigger
(item 14) is marked fired; item 1 gains the funded eval model, N ≥ 5
re-runs of the N=1 claims, and a bare-loop × model-tier baseline. GLM is
planned via the metered Z.ai API only, never the Coding Plan.

## 2026-10-09 — Anthropic: 5.5-family models and full engine/CLI wiring

`--provider anthropic` now works end to end. The adapter shipped earlier
as a wiremock-verified component but the engine had no `anthropic` arm
and `ANTHROPIC_API_KEY` was never consulted — three changes close that
and bring the model table current:

* **Capability table** — `claude-fable-5-1`, `claude-opus-5-5`,
  `claude-sonnet-5-5`, `claude-haiku-5-5` at 1M context / 128K output /
  adaptive reasoning, alongside the retained 4.x entries. Dateless
  aliases (`claude-opus-5`) are refused on purpose: they float to new
  snapshots with different windows, and the fail-loud contract is the
  point of the table.
* **Engine + auth wiring** — `build()` gained the `anthropic` arm (no
  reasoning requirement: the adapter sends no reasoning parameter, so a
  non-thinking model is configuration, not error), and the credential
  ladder resolves `ANTHROPIC_API_KEY` like the other providers'
  variables.
* **Per-provider token estimation** — Anthropic models bill text
  differently (the 4.7+ tokenizer counts ~30 % more for the same text)
  and publish no local vocabulary, so `AnthropicEstimator` scales the
  o200k count 1.25×, rounded up. Under-estimating a 1M window turns
  into a mid-task provider rejection; over-estimating just prunes a
  little sooner.
* **`temperature` is never sent** — Claude 4.7 and later answer a
  non-default `temperature`/`top_p`/`top_k` with a 400. No Loom surface
  sets one; the wire now drops it instead of faithfully forwarding a
  field the API rejects. Preserved thinking (thinking blocks bound to
  the producing model/conversation) was also audited: Loom never
  re-emits thinking blocks, so the 5.5 contract changes are satisfied
  by construction — documented in `anthropic_wire`'s module docs.

## 2026-10-09 — Linux sandbox: complete the kill cascade, tolerate absent dirs

Two Linux-only defects in the `bubblewrap` wrapper, both invisible on a
macOS dev box because the two wrappers behave differently — and there
was no CI to run the suite anywhere else:

* `--new-session` makes bwrap `setsid()` the COMMAND, moving it out of
  the process group loom placed the wrapper in. `GroupKillOnDrop`'s
  `killpg` could therefore only ever reach bwrap itself, so a policy
  timeout or cancellation leaked the whole command tree — `cargo` and
  every `rustc` under it, which is exactly what architecture.md §2
  promises a timeout prevents. `--unshare-pid` is the missing half of
  the cascade: bwrap's PID 1 carries `PR_SET_PDEATHSIG`, so killing the
  wrapper tears the namespace down and SIGKILLs everything inside it.
  `--die-with-parent` was already passed; alone it only helps when
  bwrap's *parent* dies, never on the timeout path.
* `--bind` aborts the whole sandbox when its source is absent, and the
  cargo home was bound with it on a directory that need not exist. On a
  Linux host with no `~/.cargo` and no `CARGO_HOME` (containers, CI,
  rustup installed elsewhere) *every* `run_command` and `verify`
  invocation failed at sandbox setup. The workspace keeps the strict
  bind — a missing workspace is a misconfiguration and should fail
  loudly — while cargo home, granted writable dirs, and `TMPDIR` moved
  to `--bind-try`, which skips a missing source and still binds a
  present one read-write.

The bwrap argv is now produced by a platform-independent
`bubblewrap_argv` and unit-tested on every platform: it was previously
compiled only on Linux, so on the machine it was written nothing ever
inspected the argv that carries both flags.

First CI in the repo: `fmt` + `clippy -D warnings`, and
`cargo test --workspace` on both Ubuntu and macOS. The Ubuntu job
installs `bubblewrap` and relaxes
`kernel.apparmor_restrict_unprivileged_userns`; without that the
wrapper cannot build its namespaces on a hosted runner at all, and the
Linux path stays untested — which is how both defects shipped.

The MSRV floor was a lie: `rust-version = "1.88"` while `uuid` 1.27
(the v7 id source, pinned in `Cargo.lock`) declares `rust-version
1.89`, so a 1.88 toolchain failed at dependency *resolution* rather
than at compilation. It cannot be pinned down — the manifest requires
`^1.27` — so the floor is now 1.89 and the CI job pins that exact
toolchain. Found by attempting the build in a Docker container, which
is the only way this repo gets compiled anywhere but the author's
machine.

Both Linux fixes were then reproduced in a container (Debian 12,
bubblewrap 0.8.0, aarch64): the exact argv loom emits is accepted, a
plain `--bind` on an absent source aborts while `--bind-try` skips it,
and the full `loom-tools` suite is green — including the
dropping-the-future cascade test and the fused cargo-check paths, which
macOS alone never proves. Note that a container needs `--privileged`
(or at least `CAP_SYS_ADMIN` + `CAP_NET_ADMIN`) for bwrap to bring up
loopback in its own network namespace; without it every sandboxed
command dies with `loopback: Failed RTM_NEWADDR`. GitHub's Ubuntu
runners are full VMs and do not need it.

Riding along: `resolve_in_path` now requires the execute bit, so a
non-executable file on `PATH` no longer shadows a later working entry
and then fails at spawn as a permissions error instead of the legible
"not found on PATH". The OpenAI-compatible request body sends `"n": 1`,
matching the `choices[0]`-only read of the response.

## 2026-10-09 — Anthropic messages adapter (roadmap item 14)

`loom-providers` gained an Anthropic adapter that speaks the messages
API rather than the OpenAI wire: system text as a top-level `system`
param, `tool_use`/`tool_result` content blocks (failed results carry
`is_error`), `thinking_delta` reasoning capture, Anthropic's error
taxonomy (429 → rate-limited, 529 → overloaded, 413 → context
overflow), and stop-reason mapping incl. the same calls-beat-reason
normalization the OpenAI wire uses. It streams through its own state
machine — deliberately not the shared OpenAI driver, since refactoring
that delicate path could not be re-verified live without a funded key.

The kernel stays provider-blind: `ModelRequest` grew a
`stable_prefix_messages` hint (`#[serde(default)]`, so old eval
records still deserialize) — the count of leading messages the
compiler guarantees byte-identical across requests. The default
compiler sets it to the whole projection (append-only transcript,
frozen facts); the adapter places an Anthropic
`cache_control: ephemeral` breakpoint at the end of that region.

Capabilities resolve from a small static table
(claude-opus-4-1 200K/32K, claude-sonnet-4-5 200K/64K,
claude-haiku-4-5 200K/32K; unknown ids return None, fail loud) —
Anthropic's models endpoint exposes no capability fields, so there is
nothing to reduce catalog-style. Engine/CLI provider selection stays
deferred until the multi-provider CLI work (roadmap items 15+).

Verified offline with wiremock: request wire shape, auth headers
(`x-api-key` + `anthropic-version`), cache-breakpoint placement,
tool-call assembly from partial `input_json_delta` chunks, truncated
streams reporting `length` without calls, and error classification.

Riding along: `CompiledContext.stubbed_calls` — the pruning compiler
now reports which projected call ids it rewrote to stubs this compile.
The tool loop excludes those from the cache-stub shortcut (roadmap
item 6), so a repeat read whose original body was pruned gets its full
re-bounded content back instead of a misleading
`unchanged since call <id>` pointing at a body the model can no longer
see.

## 2026-10-09 — Pruning phase 2: turn-age masking (roadmap item 10)

Read-only results older than 8 turns (configurable via `PruneConfig::
age_mask_turns`) are stubbed even below the context-window trigger, with
the same reclaim gate (batches stay episodic — one cache miss per
decision) and the checkpoint freeze intact: the projection stays
byte-stable between batches. Age masking alone never clears history —
the whole-history pass still requires the window trigger or a budget
rescue.

Measured honestly: on the current stack the longest eval tasks no
longer build large transcripts, so the mask stayed dormant in A/B
(B9/B14 both solved, no stubs fired, no regression). It ships as
bounded-growth insurance for longer horizons, after SWE-agent's
last-5-observations ablation (18.0 vs 15.0). The other roadmap pieces
are deferred with evidence: cold-cache pruning (eval requests are
back-to-back, gap < cache TTL), reasoning clearing (the free eval model
emits no reasoning traces), and usage-calibrated estimates (bytes÷3
already tracks billed input within ±20%; median ratios nemotron 0.97,
deepseek 0.88, large deepseek requests 1.22 — conservative exactly
where triggers matter).

## 2026-10-08 — Completion gate (roadmap item 8, phase A)

When the model tries to finish while files changed since the last green
check (`exit status: 0` from a command-bearing tool), the agent refuses
the EndTurn once: it lists the changed paths, asks for the relevant
checks, and quotes the original task (Terminus-KIRA double-confirm
shape). A second finish attempt is always accepted — the gate nags, it
does not trap. Fused write+verify satisfies the gate in one step, and
checks only count when shaped like commands. Free-tier A/B: the refusal
fired exactly once on the checkless canary (B2, +2 turns) and never on
the synthesis task (B15), which now converges edit→test→green in 15
turns — attributed to items 4–6, not the gate; the gate ships as cheap
insurance (542 tests green, replay made one-canned-turn drift-tolerant).
The roadmap's `todo`-tool half is deferred to a later phase.

## 2026-10-08 — Call repair and cheap re-reads (roadmap item 6)

Two robustness halves, chosen by corpus: a whitespace-trim fallback for
`edit_file` `old_string` (exact match 0 → apply the one trimmed match;
the 84-run corpus had 43 not-found failures of exactly this shape) and
a stub for repeat read-only calls — when a tool-cache hit's producing
result is still in the projection, the repeat returns `unchanged since
call <id>` instead of re-serving bounded content. Repairs are recorded
in `effects.repairs` and counted by `loom stats`. Argument aliases and
stringified-JSON repair were skipped: zero occurrences in the corpus.
A/B on the free tier (B3/B6/B9, nemotron ×1 + B9 ×2 re-runs): all
solved, 5 stub hits across 4 runs, 0 repairs (the item-5 echo already
removed the padding trigger for this model — the repair stays as a net
for models that do pad). B9's turn spread (6/12/40) is task variance,
not regression: the 40-turn run fired no stubs and still solved.

## 2026-10-08 — Multi-edit batches and edited-region echo (roadmap item 5, phase A)

`edit_file` now accepts `edits: [{old_string, new_string, path?}]`: an
atomic batch applied in order, across one or more files — if any edit
fails to match, nothing is written. Batch error messages carry
`edit {i} of {n}:` prefixes; single-edit messages are unchanged. Every
successful result echoes the edited region (±3 numbered lines, 8 KiB
cap) so the model never re-reads to confirm an edit; echo spans track
final-state positions across earlier edits in the same batch.

Measured on the edit-heavy tasks (B3/B4/B6, one run each, free tier):
all solved; turns 27 → 21; input tokens −21%; post-edit re-reads 1
across three runs (corpus baseline ≈ 4 per run); the batch form was
adopted by the model on first contact. The tree-sitter syntax guard is
deferred (heavy dependency; the verify fusion already refuses broken
Rust).

## 2026-10-06 — Process-group kill for tool commands

`run_command`'s timeout killed only the direct child; a grandchild
spawned by a shell kept running and could hold the output pipes open
(documented debt since the tool review). Fixed with `process-wrap`:

- `exec::run_bounded` spawns commands as process-group leaders
  (`ProcessGroup::leader()`), so one signal reaps the whole tree.
- The stock `KillOnDrop` wrapper only sets tokio's flag — SIGKILL to the
  direct pid, which orphans grandchildren — so a small owned guard kills
  the group (`killpg`) when the future is dropped (timeout, Ctrl-C,
  abort) and disarms itself after a successful wait, before the pgid can
  be recycled.
- Test: a marker process tree survives until the running future is
  aborted, then dies (stale marker processes are pre-killed so earlier
  failed runs cannot mask the probe).

## 2026-10-06 — Real token estimation (o200k) for census and pruning

Context accounting moves from bytes/3 (±30 % error) to real BPE
token counts (~±8 %), without putting a tokenizer in the kernel:

- `loom-kernel` defines a pure `TokenEstimator` trait plus
  `HeuristicEstimator` (the old bytes/3 behavior, the default);
  `DefaultContextCompiler` and `PruningContextCompiler` take an injected
  estimator, and the census and all prune-trigger/reclaim math are now
  in tokens.
- `loom-engine` ships `O200kEstimator` over `tiktoken-rs`
  (`o200k_base`), wired in `Engine::open`; the eval and benchmark
  harnesses use the same estimator for parity.

## 2026-10-07 — Corpus growth: B14 and B15 from shipped fixes

Round 4 of mining Loom's fix history for bugfix tasks; the suite now
spans 15 tasks (B1–B15).

- **B14 — verified result cache** (b534c65): the read-only tool cache
  served hits on the `(tool, args)` key alone, ignoring whether the
  files behind the recorded answer had changed. F2P: a content change,
  a touch without an edit, an absent file appearing, a read file
  disappearing — each a miss. P2P: unchanged repeat hit, different
  args miss, overlapping write invalidates, directory write
  invalidates beneath it, run_command clears everything, disjoint
  write keeps the entry.
- **B15 — failure evidence shaping** (9a50d23): failed `run_command`
  output went to the model raw instead of shaped into evidence. F2P: a
  failed libtest run shapes into test failures plus recent changes,
  multiple failures keep document order, a panic without a message
  still shapes its location. P2P: a successful run keeps its streams,
  an unparseable failure falls back to raw output, empty streams are
  omitted.
- Both proven SWE-bench style offline (seeds fail exactly their F2P
  set, pass their P2P set; real fixes flip everything green — 10/10
  and 6/6) and live: 10/10 gated runs at pass rate 1.0
  (deepseek-flash).

## 2026-10-07 — Verification beyond cargo

`verify` was cargo-only; it now serves the build systems the facts
scanner already detects. The tool reads the workspace's root marker
files (cargo > npm > python > go > make) or takes an explicit
`ecosystem` argument, and the command comes from a fixed
per-ecosystem table — `cargo check/test --message-format=json`,
`go vet/test ./...`, `python3 -m compileall/pytest`, `npm test`,
`make check/test` — never from model input, so no allow-list is
needed. Ecosystems without a build-agnostic check (npm) refuse the
scope rather than guess a script. New evidence parsers compress go
vet/build diagnostics, go test `--- FAIL:` sections, pytest `FAILURES`
sections (with short-summary fallback), and `compileall` syntax
errors into the same structured evidence as cargo; npm/make keep the
bounded raw fallback. The fused verify in `edit_file`/`write_file`
detects the ecosystem too (cargo when no marker) and skips with a
note instead of failing the edit when a scope cannot run. The
serialized-spec total budget rose 4,820 → 5,150 B for the new
parameter's schema; the per-tool budget (840 B) held.

## 2026-10-07 — B1–B17 baseline measured

First full tolerant-mode baseline of the 17-task suite on
deepseek-flash, 5 runs each: 61/75 gated runs (81.3%). Eleven runs
were quota-corrupted — the DeepSeek account drained mid-suite, so B8
and B9 (all runs) never measured and one B7 run aborted; excluding
quota-only failures the signal is 61/64 (95.3%). B7 (heavy task) is
the one genuine failure mode: the model burns the whole 8,192-token
reserved output on reasoning and stops at `max_tokens`. Suite cost by
harness accounting: $0.23. Live runs paused until the account is
topped up; the replay corpus keeps the 70 green recordings.

## 2026-10-07 — Micro-evals, headline economics, and `loom stats`

The efficiency-eval offline half (roadmap item 1): the suite can now
rank harness changes by call quality and economics, not just outcome.

- `loom-kernel` grows `analytics::session_stats`: per-tool fault
  taxonomy (success / invalid-input / execution / timeout / repeated /
  unknown / not-exposed / cancelled), edit-family acceptance,
  identical-call repeats (name + canonical arguments, including
  non-adjacent ones the ledger cannot see), and oversize spills with
  the bytes each kept out of context. Pure over the transcript; the
  same numbers from a live run, a stored session, or a recording.
- Every eval run report — success or failure — embeds a `micro` block
  from that function; `eval_live` also persists each run's session JSON
  under `target/eval/records/sessions/`, and a new offline test
  recomputes every snapshot, cross-checks it against the live block
  (exact equality), and writes `report-micro-<model>.json`.
- The suite headline gains an `economics` block: total and per-solved
  cost, turns per solved (mean/median), token-weighted cache-read
  ratio over successful runs, and the tool-failure rate — each field
  stating the population it is computed over.
- `loom stats [--session PREFIX] [--json]`: the same analytics over
  the durable store (`LOOM_DB`), human table or JSON. Billed usage,
  cache ratios, and prune savings are never estimated from transcripts
  — those live in live-run reports only.
- `aggregates_from` gains per-task micro rollups (tool-error,
  malformed, and edit-apply rates, repeats, spills).

Roadmap item 1 updated to reflect the shipped offline half.

## 2026-10-07 — Run_command under a workspace command policy (02fcaf3)

Backfill: the command execution policy shipped as 02fcaf3 without a
CHANGELOG entry. `.loom/commands.toml` extends the cargo-only default
(`[[command]]` rules: `timeout_secs` ≤ 3600, `max_output_bytes` ≤ 1 MiB,
`env_scrub`); a timeout kills the whole process group; a credential
scrub floor (`*_API_KEY`) always applies; the engine loads the manifest
at open and the spec advertises the allowed programs. Rejections and
timeouts surface as audited tool errors.

## 2026-10-08 — Bootstrap facts: tree, toolchains, project instructions (roadmap item 4)

The frozen Repository-facts block now carries three more surfaces so the
model stops paying early turns to discover them: a depth-limited file
tree (4 levels, 200-line cap with a `(+N more entries)` marker),
toolchain versions probed from detected build systems (cargo/rustc,
node/npm, python3, go), and the project instruction file (AGENTS.md,
falling back to CLAUDE.md, head-bounded to 4 KiB with an explicit
`first N of M bytes` notice). Everything stays in one frozen block per
task, so prompt prefix caching is untouched.

Measured (nemotron-3-super-120b-a12b:free, 15 tasks × 1 run, same
recipe as the pre-change baseline): gated pass rate 11/14 → **13/14**
(78.6% → 92.9%); B9 went from a 50-turn-cap failure to solved in 8
turns; list_dir calls collapsed ~14/run → 1/run and read_file ~25/run →
~7/run. Only B15 (hard synthesis) still hits the turn cap — a model
limit, not a harness one. Cost $0 provider-reported.

## 2026-10-08 — Sandboxed shell (roadmap item 2)

`run_command` now runs any bare program name inside an OS sandbox
instead of an allow-list: Seatbelt (`sandbox-exec`) on macOS,
bubblewrap (`bwrap`) on Linux — both pure process wrappers, so the
workspace's `unsafe_code = "forbid"` stands (this rules out Landlock).
Writes are denied by default and granted only to the canonical
workspace, the system temp dir, and the cargo home; the network is
off; the wrapper leads the process group, so bounded head+tail capture
and group kill are unchanged, and every child inherits the confinement
(a model-run `bash -c` pipeline cannot exceed its parent's grants).
Bare names are resolved on `PATH` before wrapping so a missing program
still fails with the legible "cannot run" error.

The `.loom/commands.toml` manifest is now the escalation layer:
`network = true`, `extra_writable = ["/abs/path"]` (absolute paths
validated), `sandbox = false` for trusted sandbox-incompatible tools,
plus the existing `timeout_secs`, `max_output_bytes`, and `env_scrub`
limits. The credential scrub floor still applies to every child
unconditionally. `verify` honors the same policy when it escalates its
fixed per-ecosystem commands. The default system prompt states the
sandbox contract (eval falls back to `default_system_prompt()`, so
nothing drifts).

Verified empirically: `cargo check -p loom-tools --offline` green
inside the generated Seatbelt profile (4.7 s, target/ writes allowed),
and a network probe inside the profile fails DNS resolution. New
regression test: `touch` to `$HOME` is denied by the sandbox. Tool
spec budget raised 5,150 → 5,350 B for the `run_command` description's
sandbox contract (still under the pre-compaction 5,339 B drift mark).

## 2026-10-08 — Dynamic output reservation

The per-turn output reservation now derives from the model's
capabilities instead of a fixed 8,192: `OutputReservation::Auto` (the
new default) takes the model's declared output maximum, floored at the
old default and capped at 32,768, clamped to half the context window so
input always keeps room. `Agent::with_reserved_output_tokens` pins an
explicit value (still window-clamped). Motivation, measured: the free-
tier eval lost B13 to `finish_reason=length` — nemotron declares a
235,929-token output ceiling that the fixed reservation cut to 8,192.
DeepSeek-shaped models (declared 8,192) are unchanged.

## 2026-10-07 — Live eval on OpenRouter (free tier)

The live eval arm can now run the suite against OpenRouter:
`LOOM_EVAL_PROVIDER=openrouter` with `OPENROUTER_API_KEY` and a full
model id (`nvidia/nemotron-3-super-120b-a12b:free`), fetching the model
catalog before the runs so capabilities resolve exactly like the CLI.
Report and record filenames slug the model id (`/` and `:` become `-`).
Provider-reported charges now win over the DeepSeek price table
(`cost_source: "provider-reported"`; the table stays the fallback and
free-tier ids price at $0 either way). Spot-run: B2 solved by
`nemotron-3-super-120b-a12b:free` in 3 turns, cost $0. The key was also
rotated in the account store (old `...beb6` removed, `...ef7a` active).

## 2026-10-07 — Budget-exceeded rescue in the pruning compiler

`PruningContextCompiler` could not rescue an inner
`ContextError::BudgetExceeded`: the inner compiler errored before the
wrapper's trigger ever fired, so an over-budget projection failed the
task outright. The wrapper now catches the overrun, decides stubs
immediately (the reclaim gate does not apply — the budget is already
blown), recompiles a private stubbed view of the same transcript, and
freezes a checkpoint like any other trigger, so the rescue costs exactly
one cache miss and later turns stay byte-stable. It fails closed with
the original error when nothing is prunable or the pruned view still
does not fit.

Also shipped in the eval harness: `LOOM_EVAL_TOLERATE_FAILURES=1`
opts a live run into measurement mode — per-task asserts are skipped,
every report and the suite headline still land, and the headline is
labeled `"mode": "tolerant"` (strict asserting stays the default) — and
`docs/eval.md` documents the suite's protocol end to end. The roadmap's
near-term list dropped two stale entries: process-group teardown
(shipped as 2bd4928) and this rescue.

## 2026-10-07 — Corpus growth: B16 and B17 from shipped fixes

Round 5 of mining Loom's fix history for bugfix tasks; the suite now
spans 17 tasks (B1–B17).

- **B16 — window-relative pruning trigger** (6c225d9): the trigger
  always returned the flat floor instead of scaling with `trigger_percent`
  of the model's input budget, so pruning fired as if every model had the
  smallest configured window. F2P: trigger scales with a large window, an
  extreme window saturates instead of overflowing, `should_prune` uses the
  real trigger rather than the floor. P2P: a small window still gets the
  floor, a zero-percent trigger is the floor, the comparison is strict
  (equality never prunes), a tiny total never triggers regardless of
  window.
- **B17 — atomic account activation** (5a2c1d7): `set_active` demoted
  every account before checking the target id existed, so activating an
  absent id left the provider with no active account. F2P: an absent id
  leaves the active account untouched. P2P: an absent id on an already
  inactive store leaves everyone inactive, switching to a real account
  demotes the previous one, switching to the already-active account is a
  no-op `Ok`, an empty store rejects any id, switching among three
  accounts leaves exactly one active.
- Both proven SWE-bench style offline (seeds fail exactly their F2P set
  and pass their P2P set; the real fixes flip everything green — 7/7 and
  6/6) and live: 10/10 gated runs at pass rate 1.0 (deepseek-flash), first
  try.

## 2026-10-07 — Corpus growth: B12 and B13 from shipped fixes

Round 3 of mining Loom's fix history for bugfix tasks; the suite now
spans 13 tasks (B1–B13).

- **B12 — effect-based wave scheduling** (59b9989): the scheduler
  serialized every batch containing a mutation instead of deriving waves
  from declared read/write effects. F2P: disjoint writes run
  concurrently, a write and a disjoint read run concurrently, an
  unrelated call rejoins the first wave. P2P: same-path ordering,
  read-only single wave, ancestor-aware overlap, wildcard access, model
  order within waves.
- **B13 — tool-spec compaction** (2c6dfee): serialized schemas carried
  schemars indirection and annotations into every request. F2P:
  `$ref` inlining with the definitions table dropped, `default` and
  `format: "uint"` stripped, integral minimums lose the float tail,
  singleton `oneOf` branches collapse to a plain enum. P2P: root
  `$schema`/`title` drop, descriptions/required/types survive,
  meaningful formats, non-integral bounds, multi-value `oneOf`, plain
  enums.
- Both proven SWE-bench style offline (seeds fail exactly their F2P
  set, pass their P2P set; real fixes flip everything green — 9/9 and
  10/10) and live: 10/10 gated runs at pass rate 1.0 (deepseek-flash).
- Task prompts now carry the "tests are the complete and only
  specification; expect no hidden tests" guard for all new tasks (the
  B10 lesson).

## 2026-10-07 — Corpus growth: B10 and B11 from shipped fixes

Second expansion round: two more real-bug tasks from Loom's fix history.

- **B10 — forced pagination** (dff6bd7): the read line-window
  truncated files that fit the byte budget, forcing multi-turn
  pagination of ordinary files. F2P:
  `default_read_returns_small_files_whole`,
  `oversized_default_read_fills_the_budget_not_the_line_window`; P2P:
  `explicit_limit_is_honoured`, `offset_is_honoured`,
  `empty_file_returns_empty_whole`.
- **B11 — pruning checkpoint churn** (43290a5): a session parked above
  the trigger re-decided every turn, rewriting the checkpoint and
  busting the prefix cache. F2P:
  `stationary_context_carries_the_checkpoint`,
  `repeated_decisions_are_stable`; P2P: `below_the_trigger_keeps_everything`,
  `first_crossing_adopts_a_checkpoint`, `reclaim_subtracts_stub_costs`.
- Same proofs as B8/B9: seeds fail exactly their F2P set, pass their
  P2P set, real fixes flip every declared name green; offline suite
  picks the directories up with no harness edits. Suite now 11 tasks.

## 2026-10-07 — Corpus growth: B8 and B9 from shipped fixes

First corpus-expansion round on the task-directory harness: two more
real-bug tasks mined from Loom's own fix history, each seeding the
parent-commit fault and gating on the fix commit's behavior.

- **B8 — quoted git paths** (af0f2fb): git's C-escaped porcelain output
  (tabs, quotes, non-ASCII) entered facts mangled because only the
  surrounding quotes were stripped. F2P: `quoted_paths_are_decoded`,
  `quoted_rename_decodes_the_destination`; P2P: `plain_paths_pass_through`,
  `rename_takes_the_destination`.
- **B9 — stream head+tail cap** (6a3a3b1): the output cap kept only the
  head, losing compiler errors and panics beyond the first window. F2P:
  `oversized_stream_keeps_head_tail_and_marker`,
  `the_tail_line_of_a_long_listing_survives`; P2P:
  `small_stream_passes_through_whole`.
- Both proven the SWE-bench way offline: seeds fail exactly their F2P
  set, pass their P2P set, and the real fixes flip every declared name
  green. Live spot-run (deepseek-flash): 10/10 gated runs, pass rate 1.0.
- Suite now 9 tasks (B1–B9); `bugfix_seeds_fail_their_gates` picks the
  new directories up automatically — no harness edits.

## 2026-10-07 — Task-directory harness with FAIL_TO_PASS gates

Phase 3 of the suite rigor work: tasks leave the source file and become
data, and the bugfix gates adopt the SWE-bench vocabulary.

- **Tasks as directories** under `crates/loom-cli/tests/eval-tasks/<ID>/`:
  a `task.json` (prompt, tools, workspace kind, gate, `heavy`, optional
  notes), an optional `system-prompt.txt`, and an optional `workspace/`
  tree copied verbatim into a fresh run root (`target/eval/<ID>/`) per
  run. Adding a task is now a directory, not a harness edit; the loader
  sorts, parses, and rejects duplicate ids and bugfix gates without
  FAIL_TO_PASS tests.
- **FAIL_TO_PASS / PASS_TO_PASS by test name**: the bugfix gate parses
  libtest's per-test outcomes instead of counting. FAIL_TO_PASS must be
  failing in the seed and passing after the run; PASS_TO_PASS must stay
  green; protected files are still byte-compared against a pre-run
  snapshot. Outcome gates (B2–B4) are unchanged in spirit — exact bytes,
  substrings, green suite — now declared in the same `task.json`.
- **Suite pass-rate headline**: every live run writes
  `report-suite-<model>.json` — per-task {kind, runs, solved, rate} plus
  the overall gated pass rate — so regressions have one number to move.
- Seed invariants updated: the offline test now proves each bugfix seed
  fails its own declared FAIL_TO_PASS set (and passes its PASS_TO_PASS
  set), and that B6's one-line real fix flips every declared name green.
  Existing records stay replay-valid — task ids and seed bytes are
  unchanged.

## 2026-10-07 — Outcome gates for the fixture tasks (B2–B4)

Rigor follow-up to the real-bug gates: every field task is now graded by
the workspace state it leaves behind, so "the model said done" no longer
passes a run. Lab tasks (B1/B5) stay un-gated on purpose — they are
regression instruments with pinned prompts.

- New `OutcomeSpec` per task: exact file bytes where the prompt pins them
  (B2: `greeting.txt` must hold exactly `hello eval`, one trailing
  newline tolerated), distinctive substrings where it does not (B3:
  `fn sub` in `src/calc.rs`; B4: `summaries.md` must address every source
  document by keyword), and a green `cargo test` where the task is code
  (B3: the fixture suite must still pass with ≥ 1 test).
- Gates run live-only (replay re-executes recorded edits for determinism,
  not grading); the report gains a `gate` object with per-check results,
  and `bug_fixed_rate` in the aggregates now covers B2–B4 too. Requests
  are untouched, so existing records stay replay-valid.
- New offline invariant `outcome_gates_reject_an_untouched_fixture`:
  a fresh fixture fails all three gates, and B3's seeded suite is proven
  green at the expected count so the check discriminates on the code
  change, not a broken baseline.

## 2026-10-07 — Real-bug eval tasks with outcome gates (B6–B7)

The suite's field tasks now include faults that actually shipped in this
repository, graded by outcome instead of transcript success — the shape
SWE-bench uses (FAIL_TO_PASS with protected tests).

- **B6 — the "capability lie"** (shipped `26bcf0b`, fixed `62ea5a6`):
  `parallel_tool_calls` claimed for every tool-capable catalog model.
  Seeded as a self-contained crate with the real regression tests in a
  protected file. Live (N=5, deepseek-flash): **5/5 solved**, 5.8 turns,
  13,592 input tokens mean, 85.7 % cache hit, ≈$0.0007 per run.
- **B7 — the orphaned grandchild** (fixed `2bd4928`): dropped command
  runs killed only the direct child. Genuinely hard: in measurement the
  model understood the fault and attempted real fixes but exhausted its
  turns in compile-test cycles (33–47 exchanges, both runs unsolved).
  Kept as an opt-in `heavy` difficulty probe, not a default-suite task.
- **Gate machinery**: after a gated run the harness executes
  `cargo test` in the fixture (wall-bounded), counts passing tests from
  the libtest summaries (a disabled target prints `ok. 0 passed`, so
  count is what catches manifest gaming), and compares the protected
  files byte-for-byte against a pre-run snapshot. Reports carry a
  `gate` object per run and a `bug_fixed_rate` aggregate; the live eval
  fails if any run's gate fails. An offline invariant test proves every
  seed fails its own gate as shipped and that B6's one-line real fix
  flips it green with the expected count.
- Replay: B6's records replay offline like any other task (recorded
  edits re-execute for determinism); grading itself is live-only.

## 2026-10-06 — OpenRouter provider (free and paid models)

Second adapter, one shared wire. Loom now talks to OpenRouter alongside
DeepSeek; free and paid models travel the same path — pricing is data
(zero vs non-zero), never a branch. Commits `727783d`–`82e01a9`.

- **Cost reporting** (`727783d`): `Usage` gains `cost_usd: Option<f64>`,
  set when a provider reports actual spend (OpenRouter does, DeepSeek
  does not); `Add` merges it (Some+Some = sum). `ModelEvent::Completed`
  stays the sole usage authority; `EVENT_SCHEMA_VERSION` bumps to 2.
- **Shared wire driver** (`26bcf0b`): the OpenAI-compatible plumbing is
  extracted behind a `WireEndpoint` trait — `http` (timeouts, bounded
  error bodies, `Retry-After`), `openai_wire` (request shape, chunk
  accumulation, mid-stream error objects), `wire_stream` (SSE state
  machine). An adapter now owns only configuration and error
  classification, so streaming behaviour cannot drift between providers.
- **OpenRouter adapter** (`26bcf0b`): capabilities, pricing, and
  `parallel_tool_calls` resolve from the `GET /models` catalog
  (`supported_parameters`; unlisted = serialize calls, the safe
  direction). HTTP 402 classifies as permanent `QuotaExhausted` (exhausted
  credits block even free models), 429 as retryable `RateLimited`.
  Catalog reads are bounded at 16 MiB and UTF-8-validated under the idle
  timeout.
- **Provider factory** (`10d26ac`): `EngineConfig.provider` selects the
  adapter; the engine hands catalog-driven adapters a
  `ProviderCatalog` enum (data, not a provider-named field). It enforces
  the 64 K pruning floor (`ModelWindowTooSmall`) and fails loudly with
  `UnknownProvider`/`CatalogMissing` rather than falling back.
- **Frontend-owned catalog** (`387a075`): the CLI fetches and caches the
  catalog beside `loom.db` (`openrouter-models.json`, 24 h TTL); a fresh
  cache skips the network, and a fetch failure falls back to a stale
  cache so a transient outage cannot block a run.
- **Review pass** (`62ea5a6`): fixed a wrong `parallel_tool_calls`
  claim (every tool-capable model got parallel), bounded the catalog
  download, neutralized `EngineConfig`'s catalog field, and collapsed
  duplicate provider-name constants and clocks.
- **Auth consts** (`82e01a9`): `loom-engine` names providers via the
  shared constants (`DEFAULT_PROVIDER = DEEPSEEK_PROVIDER_NAME`) — one
  definition site per name.
- Docs (`fba8c7a`): architecture §9/§10 and the roadmap rewritten around
  the two adapters, the factory, and the frontend-owned catalog.
- `cargo test --workspace` 466 passed / 0 failed / 13 ignored (live
  free-model tests `#[ignore]`d behind `OPENROUTER_API_KEY`, mirroring
  `DEEPSEEK_API_KEY`); clippy and fmt clean.

## 2026-10-06 — Action fusion and a measured context mandate

Two token-efficiency changes, both measured on the eval harness (N=5,
deepseek-flash) before being kept.

- **Fused verification** (`011fd5a`): `write_file` and `edit_file` accept
  an optional `verify` argument (`"check"`/`"test"`) that runs cargo in
  the same call, so a change is proved in the turn that made it instead
  of a separate verify round-trip. The fused output carries the same
  structured failure evidence as the `verify` tool; effects record both
  the file write and the command. Tool-spec guards relaxed to 4,820 B
  total (still ~10 % under the pre-compaction size).
- **Context mandate, trimmed by measurement**: the default system prompt
  teaches exactly two rules — batch independent read-only calls in one
  turn (they run in parallel; never mix a mutation into the batch), and
  set `verify` on writes that touch compilable code. The first draft
  (~885 B) was measured at +31 % input on B2 and cut to ~310 B, which
  held B2 flat and improved B3 by 26 % (16.0 K → 11.9 K input, 6.6 → 5.4
  turns). The eval harness now sources B2–B4 prompts from the engine
  default instead of a frozen copy, so measured and shipped prompts
  cannot drift apart again.
- Verdict kept honest: fusion adoption on deepseek-flash is low (1 of 25
  mutating calls; B3 still prefers one raw `run_command` cargo call),
  and B2's +33 % vs its pre-fusion baseline is the fixed cost of the
  mandate plus two larger specs (~0.9 KB/turn) on a three-turn task.
  B1's unchanged path moved −11 % across the same cycles, putting the
  N=5 noise floor around ±10 %.

## 2026-10-06 — Context pruning: episodic delta-reclaim gate (cache safety)

Follow-up hardening to step 2L. Pruning must be genuinely episodic — one
cache miss per checkpoint, never per turn (ADR-011). `PruningContextCompiler`
previously re-ran `decide()` and adopted a fresh checkpoint on *every* turn
the estimate stayed above the trigger, even when a frozen checkpoint already
existed, rewriting earlier projected messages and busting the prefix cache
each turn.

- `crates/loom-kernel/src/context/pruning.rs`: a new checkpoint is adopted
  only when its reclaim exceeds, by at least `min_reclaim_tokens`, what the
  frozen stubs already reclaim (new `frozen_reclaim(session, stubs)` helper).
  A checkpoint that already covers the transcript is carried verbatim, so a
  session parked above the trigger stays byte-stable.
- New test `frozen_checkpoint_is_not_recomputed_while_parked_above_trigger`
  (fails before the change, passes after).
- `cargo test --workspace` 420 passed / 0 failed / 10 ignored; clippy and fmt
  clean.

## 2026-10-06 — Context pruning: window-relative trigger (step 2L retune)

The 2L long-context benchmark (task B5: read→edit over 8 corpus files)
showed the ADR-011 flat 64 K trigger bounds context but costs ~25 % more
under prefix caching: each checkpoint re-bills the live window at
cache-miss price. The trigger is now **window-relative** — `max(80 % of
the model's input window, 64 K)` — so automatic pruning stays dormant on a
large window and only bounds context as a task approaches the wall (commit
`6c225d9`).

- `PruneConfig` (`crates/loom-kernel/src/context/pruning.rs`):
  `trigger_tokens` → `trigger_percent` (80) + `floor_tokens` (64 K), with a
  `trigger_tokens(max_input_tokens)` helper; the strategy tests pin the old
  flat threshold via a `firing()` config, and a new test covers the
  threshold math.
- Eval harness: `LOOM_EVAL_PRUNE_TRIGGER_TOKENS` forces an absolute trigger
  for measurement.
- B5 N=5 per arm (deepseek-flash, off-peak): no-prune vs flat 64 K — final
  context 127.6 K → 35.7 K (−72 %), input −47.6 %, turns equal (18.6),
  0 failed calls, but cost +24.6 %; the window-relative default arm is
  identical to no-prune (pruning never fires at a 1 M window), and the
  forced-64 K arm reproduces the flat result. Record
  `docs/benchmarks/2L-2026-10-06.md`.
- `cargo test --workspace` 419 passed / 0 failed / 10 ignored; clippy and
  fmt clean.

## 2026-10-06 — Context pruning (ADR-011, step 2L)

`PruningContextCompiler` bounds a long task's projection without mutating
the transcript; measured on a new long-context task (B5) it cuts the final
context ~72 % but **costs more** under prefix caching. Record
`docs/benchmarks/2L-2026-10-06.md`.

- New `crates/loom-kernel/src/context/pruning.rs` wraps
  `DefaultContextCompiler` and applies four deterministic zero-model-call
  strategies in fixed order — dedupe identical read-only calls, supersede
  reads of later-modified paths, drop stale errors, age out unprotected
  read-only results — each replaced by a stub that keeps `call_id`.
  Protected: the tail (≥ 20 K tokens and ≥ last 3 turns), user items,
  assistant text, reasoning, the first user item. It fires only past
  64 K estimated input and ≥ 20 K reclaimable; decisions are frozen in an
  episodic `PruneCheckpoint` returned in `CompiledContext` and passed back
  via `ContextInput`, so the projection is byte-stable between checkpoints.
- Wired on by default in `loom-engine`; `LOOM_EVAL_PRUNE` toggles it in the
  eval harness. New heavy task **B5** (read → edit over 8 corpus files,
  `ToolSet::ReadEdit`, `LONG_CONTEXT_SYSTEM_PROMPT`); offline replay now
  mirrors the live DeepSeek capability table (the stale 128 K window it
  assumed could not replay B5's ~127 K transcript).
- Benchmark (N=5 per arm, deepseek-flash, off-peak): final context
  127.6 K → **35.7 K (−72 %)**, input −47.6 %, turns 18.6 = 18.6, 0 failed
  calls — but cost **+24.6 %** and `cache_miss` +38.7 %, because each
  checkpoint rewrites the prefix and re-bills the live window at cache-miss
  price. Automatic pruning is a window-safety mechanism, not a cost win;
  default disposition pending.
- `cargo test --workspace` 418 passed / 0 failed / 10 ignored; clippy and
  fmt clean.

## 2026-10-06 — Tool-spec compaction (step 2K)

The serialized tool specs are the dominant fixed cost of a short task's
context; they are now compacted without changing what any tool accepts
(commit `2c6dfee`).

- `schema::parameters` renders the parser's own struct schema minus the
  bytes the model does not need: `$schema`/`title` dropped,
  `definitions`/`$ref` inlined (single-element `allOf` collapsed),
  `default` and integer `format:"uint"` removed, an integral `minimum`
  normalised from `1.0` to `1`, and a `oneOf` of single-value string
  enums collapsed to one `enum` list. Descriptions and field docs were
  tightened across all eight tools.
- Schema↔parser agreement is unchanged (per-struct `agreement::check`
  still passes). Two new guards pin the result: `tests/measure_specs.rs`
  (≤ 720 B per spec, ≤ 4,400 B total) and a noise-free assertion in
  `tests/spec_schema.rs`.
- Serialized specs 5,339 → **4,222 B** (−20.9 %); the B2 seven-tool set
  4,535 → 3,568 B, so B2's final-turn `tool_specs` census drops 1,511 →
  **1,189 est tokens** (−21 %). B2 N=5: turns 3.4 → 3.0, input −22 %,
  cost −24 %, 0 failed calls; B1 is unchanged within sample variance.
- `cargo test --workspace` 410 passed / 0 failed / 10 ignored; clippy and
  fmt clean. Record `docs/benchmarks/2K-2026-10-06.md`.

## 2026-10-06 — Frontend-neutral engine boundary shipped (ADR-021, step 2I)

Three commits land the boundary designed below:

- **`loom-kernel`** — the former `loom-core`, renamed; the neutral loop/domain
  crate stays free of provider/tool/HTTP/SQLite dependencies (ADR-001).
- **`loom-engine`** (new) — the composition root and control plane every
  frontend shares: `EngineConfig` + credential resolution (`auth`, `paths`),
  one concrete provider, the built-in tool registry, session lifecycle +
  persistence, and the driving API (`Engine::{open,new_session,run_task,
  save_session}`, `EngineError`). No stdout/stderr and no terminal I/O.
- **`loom-core`** is now the **umbrella facade** — the single crate a frontend
  imports — re-exporting the kernel, the engine, the providers, and the tools,
  plus the driving API at its root. `loom-cli` depends on `loom-core` alone
  among workspace crates and is reduced to args, tracing, signals, rendering,
  and exit codes.

No behavior change. `cargo test --workspace` 288 passed / 0 failed; `cargo
clippy --workspace --all-targets` clean.

## 2026-10-06 — Frontend-neutral capability surface design (ADR-021)

Design decision. Loom must not be bound to the CLI: TUI, GUI, and server
frontends share one engine, reached in-process, instead of duplicating
credential, provider, tool, and persistence wiring.

- **ADR-021 accepted (revised the same day)** — **`loom-core` becomes the
  umbrella facade**: the single crate every frontend imports, re-exporting a
  renamed neutral kernel (`loom-kernel`, today's `loom-core`), a new
  `loom-engine` composition root (config + credentials, provider/tool
  composition, workspace defaults, session lifecycle/persistence, driving API
  + command channel), `loom-providers`, and `loom-tools`.
- **Bindings are in-process (zero latency):** a frontend links `loom-core` and
  calls the engine directly; events arrive through the in-process `EventSink`.
  The versioned serializable `EventEnvelope` is kept only for an optional
  out-of-process `loom-server`.
- `loom-kernel` preserves ADR-001 (no provider/tool/HTTP/SQLite). The earlier
  draft — a *separate* `loom-engine` boundary with frontends importing several
  crates — is recorded as a rejected alternative.
- Planned as plan-iteration-2 step **2I** (validation row V26); it is the
  **first** I2 step, so the harness (2A) composes provider/tools through the
  engine and the SQLite store (2C) is wired once inside `loom-engine`.
- architecture.md §1/§7/§12 updated with pointers.

## 2026-10-06 — Tool review follow-ups

Post-review hardening of the mutating tools and the failure policy
(commit `8da1431`); no intended behaviour change for the passing B2 path.

- `run_command` now captures stdout/stderr with a per-stream cap (64 KiB) and
  discards the remainder instead of buffering the whole child output.
- `edit_file` refuses files larger than 8 MiB before reading them.
- The failure `Hint:` is clamped to keep tool content within
  `MAX_TOOL_OUTPUT_BYTES`.
- `ToolStarted` / `ToolCompleted` are emitted only for calls that run; a
  refused repeat emits no tool events.
- Documented: a timeout kills only the direct child, not its process group
  (deferred to the sandbox/policy iteration); `ledger_key` depends on
  `preserve_order` staying off.
- Verification: loom-core lib 96 / agent_loop 16 / loom-tools 72 tests pass;
  clippy clean; B2 live 5/5 success, 0 tool-call failures.

## 2026-10-06 — Loop-owned tool-failure policy

**Zero tool-call failures required** for the DeepSeek benchmarks. The first B2
run recorded one failure that was not a real fault: listing a not-yet-existing
directory is a legitimate existence probe, and nothing stopped a failed call
from being repeated blindly.

- **ADR-020 accepted** — two layers. (1) `read_file` / `list_dir` / `search`
  return a *successful* informational result when the target does not exist;
  real faults (invalid input, permissions, invalid UTF-8, non-regular file,
  timeout) stay errors. (2) the agent loop keeps a per-task `FailureLedger`
  keyed by `(tool name, canonical arguments)`: an identical call that already
  failed is refused as the new `ToolFailure::RepeatedCall` without executing,
  and any **success** clears the ledger. Real failures get a deterministic
  next-step `Hint:`.
- Engine (`agent/tools.rs`) unchanged; no tool call is automatically retried.
- Guard tests added in `crates/loom-core/tests/agent_loop.rs`; `cargo clippy
  --workspace --all-targets` clean.

## 2026-10-06 — Iteration 1 completed (mutating tools)

**B2 passed end to end, 5/5 runs** — the second and last Iteration 1 success
criterion. `docs/benchmarks/B2-2026-10-06.md`.

- **ADR-019 accepted** — `write_file`, `edit_file`, `run_command` added to
  `loom-tools`; registered in the CLI; the system prompt now permits writes
  and commands. No engine change (mutating calls already serialize the batch).
  `ToolOutput`/effects deliberately unchanged — deferred to iteration 2 step
  2B/2G.
- `run_command` runs bare allow-listed programs only (no shell); a non-zero
  exit is a successful, model-visible result.
- The eval harness gains a generated fixture crate and `LOOM_EVAL_TASKS`
  selection; B2–B4 are now runnable (B1 keeps its 2026-10-06 baseline).
- `crates/loom-tools` unit tests: 70 passing. `cargo clippy --workspace
  --all-targets` clean.

## 2026-10-06 — Iteration 1 freeze lifted

**B1 passed end to end.** Six live runs (5× deepseek-flash, 1×
deepseek-v4-pro), all successful, zero retries, zero dropped events. Full
per-run records and aggregates: `docs/benchmarks/B1-2026-10-06.md`.

- **ADR-004 addendum** — implementation contract changes recorded under the
  §17 freeze rule (commit `cb6119d`): `TaskError::Internal` split from
  `Protocol` (internal defects are never retried); `events_dropped` is
  sampled after the terminal event (final-flush race fixed).
- **ADR-006 addendum** — `ContextInput` gains required `model: &'a str`
  (commit `8f1447c`): per-model budget policy requires the model id in the
  compiler's scope.
- **ADR-012 accepted** — Iteration 2 scope merged into a single definition
  (`docs/iteration-2.md`; architecture §18 now defers to it). Long-term
  memory and `session_search` move to Iteration 3. Three seams settled
  ahead of write tools: tool effects recorded at execution time,
  `ArtifactRef` out-of-context result storage, and **persist-then-commit**
  turn ordering (durable before in-memory, superseding the former §18.2
  wording).
- `docs/plan-iteration-2.md` completed: ordered steps 2A–2H; the evaluation
  harness (B1–B4, N ≥ 5 runs, record/replay provider, context census) is
  step 2A and gates all optimization work.
- `docs/iteration-2.md` rewritten as the merged single definition, updated
  with B1 evidence (input tokens 50–90× output; prefix-cache economics;
  run variance).

Iteration 1 contracts in `docs/architecture.md` §1–17 remain the baseline
that Iteration 2 extends.
