# SWE-bench N=5 full-vs-bare contrast — kilo nemotron-3.5-lightning (2026-11-19)

Second A/B at the maintenance bar (N ≥ 5 medians) for G4/G5 — the
weak-model contrast the 2026-11-07 strong-model control left open.
Vehicle is free-tier, selected for throughput (`~216 tok/s` measured
streaming; the lighter `lfm-3-1.7b` was rejected for its 8192-token
output cap on a reasoning model, `flint-v1.0` for half the speed).

## Vehicle

- Provider: `kilo` custom OpenAI-compatible gateway (free),
  model `kilo/nvidia/nemotron-3.5-lightning:free-1M-txt`
  (MoE 3B-active/30B; 1M ctx, 64K out)
- 5 frozen instances: django-11239, sphinx-7748, scikit-learn-14141,
  sympy-13974, astropy-12907 (same set as 2026-10-23 and 2026-11-07)
- N=5 runs/arm, `--jobs 2`, `--max-turns 100`, official scorer per run;
  both arms share one musl `loom` binary (`target/eval/loom-linux/loom`)
- Cost: $0. Four harness fixes were prerequisites (unpinned-manifest
  trust gate stripping `sandbox = false`, anti-cheat ref-strip dangling
  `main`-branched HEADs, `rust:1` image below MSRV, keyring crate not
  musl-safe); see git log 2026-11-19.
- Artifacts: `target/eval/n5-kilo-full/`, `target/eval/n5-kilo-bare/`
  (sweeps, predictions-1..5, -selected); scorer reports
  `kilo__nvidia__*.json` (12 files, repo root)

## Results

| Arm | Runs resolved | Median | Mean | Patched | Requests | Prompt tokens | Cache |
|-----|---------------|--------|------|---------|----------|---------------|-------|
| full | 1,1,1,0,1 | **1** | 0.8 | 25/25 | 2332 | 54.13M | 92.3% |
| bare | 1,1,1,1,1 | **1** | 1.0 | 25/25 | 2069 | 42.40M | 91.8% |

Per-instance (resolved runs / 5):

| Instance | full | bare |
|----------|------|------|
| django__django-11239 | 0/5 | 0/5 |
| astropy__astropy-12907 | 0/5 | 0/5 |
| scikit-learn__scikit-learn-14141 | 4/5 | 5/5 |
| sympy__sympy-13974 | 0/5 | 0/5 |
| sphinx-doc__sphinx-7748 | 0/5 | 0/5 |

Selected (best-of-5): full 1/5, bare 1/5. Paired contrast: 5 ties,
0 wins, 0 losses; full spent fewer turns on the selected view but that
is selection, not loop cost — sweep totals are the honest cost numbers.

Integrity flags (weak): full 4 runs, bare 3 — `github.com` URL in
scikit-learn tool outputs, one astropy pip install. Counting only
clean solves: full 0/5 median, bare 1/5. Direction unchanged.

## Verdict

- **G4/G5 is null at the nano tier.** Both arms sit at 1/5 median,
  solving exactly the same single instance (scikit-learn-14141, the
  same one the 2026-10-23 probe resolved). The probe's directional
  1/5-vs-0/5 does **not** replicate at N=5.
- **Full costs 1.13× requests and 1.28× prompt tokens** for identical
  outcomes — cheaper than the strong-model control's 1.9×/1.8× (the
  completion gate prunes more on a weaker model) but still no lift.
- With the 2026-11-07 strong-model control also null, the harness-lift
  claim is now measured null on both ends of the model-tier range at
  the maintenance bar. The unexplored gap is the mid tier; two nulls
  shift the burden of proof onto any further contrast having a
  concrete reason to expect a different sign.
- The four eval-path regressions found en route (trust gate, ref strip)
  were post-2026-11-07 commits the previous sweep never exercised;
  they are fixed with tests, but they voided nothing retroactively —
  the 11-07 runs predate them.

## Mechanism (post-hoc, from run streams)

Turn-cap analysis over all 50 run streams: full hit the 100-turn
ceiling in 21/25 runs (avg 93 turns), bare in 15/25 (avg 82); patches
were produced in 25/25 runs both arms. So the nano model fails by
*wandering to the cap with a wrong patch on disk*, not by quitting
early — the failure mode loop shaping treats (early quit, context
loss) barely occurs, and persistence cannot correct wrong
localization. Combined with the suite's bimodality (instances at 0/5
or 5/5 in both arms for both vehicles), a lift had essentially no
band to appear in. Any future loop-lift measurement must pick
instances from the vehicle's marginal band (bare pilot score 1-4/5),
or it measures nothing.

