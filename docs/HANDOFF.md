# Agent handoff — Storyteller OneClick Lite recovery

## Post-beta backend swap — 2026-12-13

After `v0.2.0-beta.2` user testing, the user directed three fixes: remove the Whistle backend and replace it with the lightweight Parakeet TDT 0.6B v3; fix slow Whisper/CUDA downloads; and fix the stuck Analyze stage (single worker) plus Whisper GPU initialization failure despite 15.6 GB free VRAM. All three are implemented on `main`, plus the follow-up Parakeet auto-GPU option, Analyze progress-visibility fixes, and the lone-`▁`-token parser fix; the full workspace suite passes (215 tests). This section supersedes the Whistle-as-default guidance below.

- **Whistle removed, Parakeet adopted.** `storyteller-core/src/whistle.rs` is deleted; `parakeet.rs` parses `parakeet-cli --print-segments` stderr token sections (10 ms units, `word_start` grouping, punctuation folded into the preceding word, `▁` stripped). `TranscriptionBackend::Parakeet` replaces `Whistle` with `#[serde(alias = "whistle")]`: saved Whistle selections and schema-2 records load as Parakeet, and legacy Whisper jobs restart Analyze with Parakeet while staying paused. The engine is `parakeet-cli.exe` from the same pinned whisper.cpp b5130 bundle, run with `--threads 2 --no-gpu` (CPU) or `--device 0 --threads 2` (auto GPU, next bullet), up to eight chunk WAVs per invocation, Automatic/1–16 CPU workers like Whistle had. Chunk policy: 17.5 s target, 20 s ownership cap, 25 s input cap (2.5 s context per side). Model: `ggml-org/parakeet-GGUF` `ggml-parakeet-tdt-0.6b-v3-q8_0.bin` (669 MB). The `transcribe_whistle` example became `transcribe_parakeet`.
- **Parakeet auto GPU when available.** The user noted parakeet-cli defaults to GPU and asked for automatic detection. `TranscriptionEngine::Parakeet` carries `gpu: bool`; `AnalyzeRuntime::discover` applies the same eligibility rule as Whisper Turbo (NVIDIA device, ≥4 GiB free VRAM) and then runs exactly one GPU worker — extra processes would duplicate VRAM and time-slice one device. GPU Parakeet requires the same CUDA offload proof as Whisper (shared ggml `whisper_backend_init_gpu`/`whisper_model_load` diagnostics), and GPU initialization failure stops the silent CPU fallback. The pipeline slug is device-keyed (`chunked-parakeet-cpu-v1`/`chunked-parakeet-gpu-v1`), the settings summary and queue row report the auto device, and enqueue clamps Parakeet to one worker when a GPU is ready.
- **Analyze no longer looks stuck.** The user reported the stage sitting at 5% with a static activity text. Two silent phases caused it: the sequential ffmpeg silence search for every synthetic cut boundary (Parakeet's 20-second ownership means hundreds of searches on long books — minutes before workers start) and worker start until the first chunk fully decodes. Refinement now reports live "Refining cut points · k of n checked" progress through the observer (`PlanningProgress`), and `collect_worker_results` announces a zero-progress transcription event at start. The percent stays owned-audio-based — no fabricated progress; the activity text is what moves.
- **Lone `▁` token parser fix.** The user's first CPU Parakeet book run failed with "Parakeet returned a token without text": parakeet-cli legitimately emits a lone `▁` word-start token (vocab id 7863 — digit runs like "12:30" tokenize as `▁` + fragments). The parser rejected empty text after stripping `▁`. Now such a token opens a word that following fragments fill; a word that stays empty is dropped, and the segment-identity check still guards transcript completeness. The regression fixture is a real parakeet-cli b5130 capture (8.29 s clip, reproduced on this machine). Also verified while investigating: parakeet-cli enforces no input-length bound and no windowing — a 27.1-second clip decoded in one pass; the 20 s ownership / 25 s input bound is application chunk policy, and the model reports `n_audio_ctx = 5000`.
- **Downloads use `curl.exe`.** `Invoke-WebRequest` buffers progress records and crawls on large files; `download_verified` now prefers `curl.exe` (Windows 10 1803+) with retries, falling back to PowerShell only when curl is absent.
- **cuBLAS added to the bundle — GPU init root cause.** The official CUDA archive omits cuBLAS although `ggml-cuda.dll` hard-imports `cublas64_11.dll`/`cublasLt64_11.dll`, so GPU initialization failed on healthy machines. The installer also downloads NVIDIA's verified PyPI wheel (`nvidia_cublas_cu11` 11.11.3.6 win_amd64, 427 MB) and extracts those two DLLs into the shared bundle (22 hash-verified files). The "stuck in Analyze with 1 worker" report matches a Whisper GPU job whose initialization kept failing; Parakeet keeps multi-worker Automatic.

Real-engine acceptance (Parakeet CLI capture on the user's machine, cuBLAS-loaded GPU run, auto GPU Parakeet detection) is still pending; hosted checks have no GPU.

## Authorized beta packaging — 2026-12-13

The user explicitly requested a release for testing and settling R5 acceptance. `release/v0.2.0-beta.2` is based on `main` at `2fba2ed`, which contains the complete merged PR #32–34 stack (#32 bounded model reuse, #33 contextual inputs, #34 live progress). This authorization covers only this Windows x64 prerelease; it does not authorize a stable release. Package versions and the lockfile identify `0.2.0-beta.2`. The release workflow gates publication on strict locked workspace checks, the native release build, native Dark/Light fixture/input checks, package provenance/hashes and packaged paused recovery, and uses `--prerelease --latest=false`. Run [49040349906](https://github.com/skypie0102/storyteller-lite/actions/runs/49040349906) passed the full gate in 13m14s and published the prerelease; the ZIP SHA-256 is `29d4dc0ef322daaf113949776bb1be33fcbfb245f141a9cf504949f99609df7d`. See [beta release notes](releases/v0.2.0-beta.2.md) for the user test plan. Real NVIDIA, full-book and reader acceptance remain open; stable v0.1.0 remains historical.

## Active rebuild — 2026-10-05 (status reviewed 2026-12-13)

PR #30 merged the validated R0–R4 English-only Whistle rebuild into `main` at `e04853cb26475a6aa94d8b5c658713473f7e3e7a`. The user then authorized optional Whisper implementation on `feature/optional-whisper-gpu`. Keep Whistle as the lightweight default; Whisper Turbo Q5 is an explicit optional NVIDIA CUDA backend. This authorization supersedes the earlier Whistle-only rule. There is no automatic backend fallback or historical archive import. Read [REBUILD.md](REBUILD.md) and [RUNTIME.md](RUNTIME.md) for the contracts and acceptance limits.

The user requested **Dark by default with a Light option**. Settings → Appearance → Theme now switches custom and native widget palettes immediately and saves `appearance.json` separately from jobs. Startup restores that choice before opening the window; missing/unreadable preferences use Dark. Native Windows checkpoint [37216454960](https://github.com/skypie0102/storyteller-lite/actions/runs/37216454960) passed formatting, strict locked UI Clippy/all targets, all six UI tests, the native build, all 96 Dark/Light scenes at compact/standard/200% sizes, input checks in both themes and keyboard switching/saved-choice restoration at both normal sizes. Validated source is `855a086fbbb9ee88901d884fa294e2cf2133b412`; final documentation/screenshots and removal of temporary CI preserve that compiled source. All scenes were inspected; [UI.md](UI.md) retains nine screenshots and hashes. PR #31 is merged into `main` at `afb28e5d619a7be2712df51a99797cf02f3dffef`; the separately documented GPU/full-book release acceptance remains open.

The user subsequently narrowed transcription to **English only**. Force `--audio-language en` for Whistle and `--language en` for Whisper; do not restore the adapter language option or automatic detection. Keep the pinned shared 16.9 MB Whistle model: removing application language options does not shrink its weights. Recovery must preserve explicit foreign requests for a clear worker-preflight failure without invalidating other books, and migrate absent/auto settings to English. The adapter profile changed, so older Analyze and downstream fingerprints must not be reused.

Optional Whisper support is implemented in [merged PR #31](https://github.com/skypie0102/storyteller-lite/pull/31). Windows run [37211560379](https://github.com/skypie0102/storyteller-lite/actions/runs/37211560379), source `8fb11d4e0172541e7818c5c46fde5731f129aa5d`, passed strict locked workspace Clippy, all 183 tests, native build, 48 scenes/input checks, Whistle smoke, native Turbo English JSON, stopped GPU fallback and packaged recovery preserving the GPU backend/model/one-worker setting. Its sole failure was a Rust 1.99 formatter difference in one test; formatting-only source `9190f50c215d0ed29579a4a244abb6fda428dbea` passed the separate [formatting check](https://github.com/skypie0102/storyteller-lite/actions/runs/37215449790). The final commit retains verified screenshots/provenance and removes the temporary workflow without further compiled changes. Actual NVIDIA execution/throughput, resident-model optimization and full-book acceptance remain pending; do not describe hosted CPU validation as a GPU benchmark. Both rebuild follow-ups are merged; the v0.2.0-beta.1 Windows pre-release was cut the same day for hardware testing and is described next.

**Status update 2026-12-13 — v0.2.0-beta.1 pre-release.** Tag `v0.2.0-beta.1` (`ba8b806a3ce41f124b35623f12d9421e78006ac1` on `release/v0.2.0-beta.1`, published 2026-10-05) is a GitHub pre-release with `StoryTeller-Lite-v0.2.0-beta.1-windows-x64.zip` plus its `.sha256`; all crates are versioned `0.2.0-beta.1`. It was built explicitly for real-hardware testing. The release branch is `main` (`3ac58a8`) plus nine commits from three R5 PRs: #32 `feature/whisper-bounded-batches` (reuse the Whisper model across bounded groups of independent chunks, merged at `62c17e4`), #33 `feature/contextual-audio-windows` (word-boundary protection and larger Whisper inputs, merged at `d479774`) and #34 `feature/whisper-live-progress` (live owned-audio progress and per-part activity during long Whisper batches, merged at `49096c4`), all merged into `main` on 2026-12-13. Each slice passed its temporary checkpoint validation before its CI was removed.

Next work is the remainder of R5 long-book hardening and acceptance: #32–#34 are merged, measure real NVIDIA GPU execution/throughput and representative multi-hour books on both backends, then rebuild the Windows package, repeat reader interoperability, and prepare the next release. The beta pre-release is hardware-testing evidence, not release acceptance, and a merge is not release acceptance either. The published v0.1.0 stable stays historical. See the ordered R5 work in REBUILD.md.

The first R5 slice is merged through [PR #32](https://github.com/skypie0102/storyteller-lite/pull/32): Whisper gives the pinned CLI up to eight independent <=30-second inputs per invocation, one model/context and separate JSON outputs. Inference remains sequential with one GPU worker; Whistle keeps one input per CPU worker. Require the entire group before progress advances, remove its temporary WAV/JSON files, and preserve cancellation/CUDA-fallback rejection. Windows checkpoint [37231217153](https://github.com/skypie0102/storyteller-lite/actions/runs/37231217153) passed formatting, strict locked core/application Clippy, all 181 tests, expanded six-worker Whistle smoke, native Turbo one-load/two-input JSON and multi-window fallback rejection/cleanup. Source is `f4719bd273bbe24cfbf820bdf7c825036596527d`; evidence/docs and temporary-CI removal preserve compiled source. Verified artifact hashes and gate counts are retained in [runtime-validation/whisper-reuse.json](runtime-validation/whisper-reuse.json). This is bounded model reuse, not whole-book residency or measured performance.

The foundation introduces `storyteller-application` for native runtime and pipeline execution, model-specific word-time normalization, hard-capped 25-second chunk planning, and schema-1 recovery migration. Preserve the established queue/review/publication contracts. Validation status belongs in REBUILD.md; do not infer release readiness from historical passes below.

The application lifecycle scaffold implements `ApplicationController`: it privately owns the queue, worker, recovery and durable review mutations. Slint callbacks dispatch `ApplicationCommand`; rendering reads borrowed snapshots with independent queue/runtime revisions. Do not reintroduce `Rc<RefCell<JobQueue>>` in the desktop shell. Idle polls do not write recovery or reload review reports; model updates replace only changed rows. Dependency scans/downloads run in the application background task. Startup failures continue to the next waiting book on the next poll, while pause-after-current remains authoritative. New books cannot start until the previous thread is joined, and cancellation survives a review handoff. Closing saves interrupted state before cancelling/joining the processing worker. Fourteen original controller regressions cover these rules. Windows checkpoint [37189418973](https://github.com/skypie0102/storyteller-lite/actions/runs/37189418973) passed all 135 tests, strict checks, native Slint build, Whistle smoke and packaged recovery on `24f128886f24cd8bf9cefa83b3a3e8b020c78c3e`. The superseded UI recovery file and temporary workflow were removed after this pass.

R3 now has typed `StageArtifacts`, flushed atomic version-2 manifests with SHA-256/length verification, and cancellable resume preflight. Old path-only manifests are not trusted. Review completion reseals the edited report before starting a new worker. Publication requires an independently created `ValidatedEpub`, verifies the staged bytes, saves a job-owned intent outside disposable stage directories, and uses a same-directory no-overwrite commit. Validate always reruns after relaunch; a matching intent plus matching output bytes permits recovery after commit. Unrelated or modified outputs must never be overwritten. Windows checkpoint [37192046677](https://github.com/skypie0102/storyteller-lite/actions/runs/37192046677) passed strict locked workspace checks, all 154 tests, the native Slint build, Whistle integration and packaged recovery at `9ec8847b16416466b3bbfd83f6081c74ea2351c7`. The real builder/validator/worker regression proves that all seven cached checkpoints cannot bypass output checks: matching output recovers, missing output republishes and changed output fails without overwrite. The temporary R3 workflow was removed after this pass. See REBUILD.md for the full contract and limits.

R4 rebuilds the native UI as New book, Queue and Settings, with output-folder selection, guarded submission, compact processing/review panels and explicit cancellation/exclusion consequences. `ReviewSession` owns cached report/evidence loading with cancellation, request coalescing and job/generation guards; `AudioPreview` owns ffplay on a separate worker. Seeking does not reload evidence, and changing segments or leaving review stops playback. Keep all filesystem/ZIP candidate loading and process waits out of the UI timer. [UI.md](UI.md) describes the behavior and actual compiled Slint fixture harness. Windows checkpoint [37199779738](https://github.com/skypie0102/storyteller-lite/actions/runs/37199779738) passed formatting, strict locked workspace Clippy, all 164 tests, the native build, 39 compact/standard/200% scenes, keyboard/pointer checks and packaged relaunch recovery at `47e74e944fbdcd691c2956050ed26ae4c961f51f`. All 39 scenes were inspected; representative screenshots and hashes are retained in the UI guide. The temporary R4 workflow was removed after the pass, with compiled source unchanged. R0–R4 are validated and merged into main; R5 full-book acceptance remains open, the v0.2.0-beta.1 pre-release exists for hardware testing, and no rebuilt stable release has been published.

The user's worker follow-up defaults new books to **Automatic**, displays available CPU threads/RAM and a starting recommendation in Settings, and raises manual selection to 1–16. Detection runs with the background runtime scan; unknown CPU or RAM falls back to one. Resolve Automatic before enqueueing, and preserve that concrete count across recovery. The heuristic is not a throughput benchmark; do not imply a GPU transcription backend exists in the pinned CPU runtime. Windows checkpoint [37203054403](https://github.com/skypie0102/storyteller-lite/actions/runs/37203054403) passed all 171 workspace tests, strict locked checks, native UI build/scenes/input checks and packaged recovery at `e59482318b661621309179f918dc5056ad48c912`. Real Whistle checks verified Automatic and 135-second transcription with six native workers for six chunks, plus timing, coverage, silence and cleanup. The hosted four-thread runner recommended two workers; this is runner evidence, not a profile of the user's computer. The updated six Settings renders were inspected; all other 33 scenes matched the earlier inspected capture. The temporary workflow was removed after the pass, with compiled source unchanged from this worker checkpoint.

The English-only foundation passed Windows checkpoint [37186176210](https://github.com/skypie0102/storyteller-lite/actions/runs/37186176210): strict workspace checks, all 121 tests, native/application English speech and silence, the Slint build and packaged relaunch recovery with absent-language migration. Superseded Whisper implementations and the temporary checkpoint workflow have been removed. Product source was validated at `df1e49faece11e28a0cb11bb0c79a5a91defea43`; see REBUILD.md for precise evidence and remaining acceptance work.

The following checkpoint history describes the released v0.1.0 baseline and earlier reconstruction. It is retained for provenance; current source and the rebuild contract take precedence where the transcription architecture changed.

Read this file before making substantial changes.

## Current repository truth

- Repository: `skypie0102/storyteller-lite`.
- Canonical Rust + Slint implementation branch: `main`.
- `recovery/rust-slint` is retained as reconstruction history; `main` is current implementation truth.
- P1 bounded Whisper chunk workers are implemented and Windows-validated.
- P2 includes durable per-segment review decisions, reduced manual allocation, Smart/ReviewAll edge behavior, supplemental Introduction/Credits rendering, bounded EPUB image discovery, lazy image text evidence, deterministic image scoring, conservative Smart Graphic Readout assignment, manual bounded Graphic Readout allocation, and native image-target Media Overlay rendering.
- The automatic Graphic Readout implementation was integrated as `9673dc7a6f41493e13b24724b3123659fcbaa271` after Windows validation run `34826426511`.
- Manual Graphic Readout allocation was integrated as `a27df630a8626d1c0ba846deca8f44acde125fe8` after final Windows validation run `34918789594` passed rustfmt, strict Clippy, full workspace tests, the native Slint build, and the aggregate gate.
- P3 main Slint alignment is functionally complete for the supported 820×620 minimum window. The validated sequence includes mixed review presentation (`1a645685549a0796b960d18723bb0cd42799c79d`, run `34919543203`), real stage elapsed time (`c79c834328edabc4fef72d0d0cd5fb8343499411`, run `34926648718`), responsive creation (`c8a6461eaeb4d2535af26172876b729cf0d2abf5`, run `34927154367`), responsive active/review/queue controls (`17ef8d7948a04d74fd1f0ea3a60a0e8da140e8b8`, run `34927928639`), dedicated Review Audio presentation (`1602021a9c52eadb66fa7bc73937e56dacfd4c57`, run `34952813936`), locally scrollable queue/recent (`26d11580e328da36d7a6169be22ec91e2ef3a157`, run `34953863269`), locally scrollable Settings (`e98adae2dc0fff77923fd62d02768c9b01609e8f`, run `35058804437`), and final compact review/settings polish (`fe5b140b2319229b4083c6aa4d1c7d386a604bbd`, run `35059503255`).
- The first P5 interoperability slice is integrated as `ef7900ceb5efd3541d8b33f056d3f3ff8d9920e8`. It adds standards-clean representative EPUB fixtures, a manual EPUBCheck 5.4.0 gate, required Media Overlay `epub:textref` output, and matching internal-validator enforcement. Final interoperability run `35065877026` passed rustfmt, strict core Clippy, core tests, fixture export, pinned EPUBCheck checksum verification, and EPUBCheck on text-overlay, supplemental Introduction/Credits, and Graphic Readout outputs.
- A first real reading-system interoperability gate is integrated as `d508c9d0a818835e75ace7ad6384c2eeb2efe9de` plus `46ad99931b0c5eccc8f70fe8e4b79b11e2ea9409`. The manual-only Thorium workflow pins Thorium Reader 3.5.1 for Linux amd64 to SHA-256 `72ab951d4963500b68c91a6496c662f30698dc27422a1b1af720b1cfbdfd327e`, exports the same text/supplemental/Graphic Readout fixtures, and opens each in an isolated Xvfb-backed Thorium profile. Validation run `35220207088` passed all three cases, requiring the real reader process to remain alive and to persist an imported publication. This is deliberately import/open evidence only; it does not claim automated audible Media Overlay playback or synchronized-highlight verification.
- Manual acceptance evidence now also exists for the three published interoperability EPUB artifacts: all three were tested and reported to work normally. The reader/version was not recorded, so keep this as manual acceptance evidence rather than a reproducible reader-specific gate.
- Validated resume preflight is integrated as `19ecde9b5082393a9ccb056a3abe189bfa89393a`. Worker startup now revalidates both semantic checkpoint fingerprints and stage artifact manifests before reusing cached stages; the first invalid stage truncates downstream checkpoints. Core run `35067743420` passed rustfmt, strict core Clippy, and core tests.
- Durable paused relaunch recovery is integrated as `8c0c3d35dff44e0d616077d627a3a4e1e5c478fe`. Recoverable jobs persist to a versioned queue snapshot, interrupted Running work restores as Waiting, restored work never auto-runs, terminal jobs are omitted, and a job that was waiting at Review Audio is rewound before Review Audio so unresolved human review cannot be bypassed across relaunch. Final Windows run `35068910791` passed rustfmt, strict workspace Clippy, all workspace tests, and the native Slint build.
- P5 Windows packaging/runtime hardening now includes per-user owned runtime storage (`234064e2a70f4fafbab7ee34be5bc5ffbc7fbc05`), a self-describing/verified manual developer-test package (`503ada36a0f000abf9dfd581f4941d6242f7654d`), and one shared app-data-root contract across runtime setup/import/recovery (`b236c503b73fc2829ad8830d4084cd93cb0d1a22`). Automatic FFmpeg/whisper/model installs no longer require the executable directory to be writable. Final shared-root Windows run `35076642104` passed strict UI Clippy, UI tests, and the native Slint build.
- Relaunch recovery durability now also includes unreadable-snapshot quarantine (`893bfcfa7079883e135d974f46a16720c8354087`, Windows run `35078267500`), crash-safe temp/backup publication (`b2717c08aa52477afb0e7a638bdab43a9947544d`, core run `35086646029`), and backup-aware quarantine when only an unreadable fallback remains (`5100c90ecb992b09f25751225caab55191fd5f9e`). Malformed recovery state is preserved instead of being silently overwritten or deleted.
- StoryTeller-owned whisper.cpp acquisition is reproducible and verified: automatic Windows x64 CPU/CUDA downloads are pinned to upstream binary build `b5130` with fixed asset names and SHA-256 digests (`e34a1197c60024706e6ad862d4a508d42fecbcda`, Windows run `35087149145`), and automatic Download missing no longer scans for or silently imports unverified legacy whisper archives (`e30068e07a2e170dda689e58503fd69399cc636f`, Windows run `35097393779`). Explicit local/import/PATH runtimes remain supported.
- Automatic FFmpeg acquisition is now pinned to Gyan/Codex FFmpeg `9.0.1` Essentials with a compiled-in SHA-256 (`b0ef2665afbedb53c5093d86acec5d6e15014cb7`, Windows run `35098920875`) rather than the moving `ffmpeg-release-essentials.zip` alias.
- The permanent packaged relaunch smoke is wired into the developer-test Windows build. `2bd99a0f145f3c5669d8202719fdc5949d84aed6` covers interrupted Running → Waiting recovery in a paused queue (Windows run `35081323895`), and `fee9ada9dbf4b46ffe9d03796617eee6ac8ecebb` extends the same packaged smoke to prove NeedsReview rewinds before Review Audio while preserving explicit Resume queue behavior (Windows run `35179721389`).
- All temporary validation PRs through this checkpoint are closed without merge. Validated product/docs changes are integrated into `main`; temporary validation workflows, patch helpers, and validation-only merge commits are not treated as implementation truth.
- A public portable-release path now exists for explicit `release/vMAJOR.MINOR.PATCH` branches. The release workflow requires Cargo/package version agreement, reruns the full Windows release gate, verifies provenance and hashes, exercises packaged relaunch recovery, and creates a GitHub Release only after all checks pass. The executable remains unsigned; no installer or auto-update channel exists yet.
- Public `v0.1.0` is released from commit `f208abbd9ee27eb19cb3ed2f802a8ecda17c38c8`. Windows release run `35302413893` passed release identity, rustfmt, strict workspace Clippy, all workspace tests, the locked release build, package provenance/hash checks, packaged relaunch recovery, archive verification, artifact upload, and GitHub Release publication. Tag `v0.1.0` points to that exact commit. The release assets are `StoryTeller-Lite-v0.1.0-windows-x64.zip` plus its `.sha256`; the executable is unsigned and there is no installer or auto-update channel.
- `v0.2.0-beta.1` is a published Windows pre-release (tag and `release/v0.2.0-beta.1` branch at `ba8b806a3ce41f124b35623f12d9421e78006ac1`, 2026-10-05) cut for real-hardware testing. It carries the R5 PR slices #32 (bounded Whisper batches), #33 (contextual audio) and #34 (live Whisper progress); #32–#34 are merged into `main`. It is the first rebuilt artifact published; no rebuilt stable release exists yet.
- Recovery CI remains manual/opt-in to avoid unnecessary hosted-runner use. GitHub runners may be used when they are the right validation tool; before rerunning after a failure, inspect the full logs and likely downstream failure surface, batch fixes, and make the next run a meaningful near-final checkpoint rather than using Actions as an edit/compile loop.

Historical branch names and SHAs in recovered transcripts are clues only. Inspect the live branch before relying on them.

## Product identity and authority order

Storyteller Lite is the Rust + Slint successor to Storyteller OneClick. The old app is a behavioral reference where useful, but Lite is deliberately smaller and must not become a line-for-line port.

Use these references in order:

1. live source on `main` for implementation truth;
2. `docs/HANDOFF.md` for current implementation handoff;
3. `docs/ROADMAP.md` for current product/pending-work truth;
4. `docs/UI.md` for the active rebuild UI and `docs/ui-guides/README.md` for historical mockup provenance;
5. `docs/RUNTIME.md` for owned external runtime behavior;
6. `docs/recovery/*.md` for recovered historical evidence and test vectors.

Installer archaeology is demand-driven. Do not recover unrelated legacy behavior unless a live Lite decision is genuinely ambiguous.

## Product decisions that remain authoritative

Keep the queue-first seven-stage flow: Prepare → Analyze → Align → Review Audio → Encode → Build EPUB → Validate. Keep one real overall progress bar, automatic CPU allocation, Automatic CPU/RAM recommendations with manual 1–16 workers for newly queued books, Smart/ReviewAll unmatched-audio policy, conservative automatic review, bounded/lazy OCR, and a reduced allocator for unresolved audio. Failed books remain failed/retryable but do not stall the queue unless explicitly paused.

Resume must reuse only a validated contiguous checkpoint prefix. Relaunch recovery must never silently continue work: recovered jobs come back in a paused queue and require the existing explicit Resume queue action.

Do not restore manual CPU allocation, word-level synchronization, the old activity-console-first UI, Runtime Health, process-now flow, broad runtime path controls, EPUB standardization/CSS editor controls, a permanent OCR toggle, or the old general-purpose split/merge/trim/rules allocator.

## Current pipeline behavior

### Prepare / Analyze / Align

Prepare fingerprints and stages sources. Analyze transcribes deterministic bounded chunks, prefers chapter/silence-aware boundaries, runs at most the selected 1–16 independent Whistle processes, and merges chunk-local timestamps into one validated global transcript. Temporary PCM chunks are removed after Analyze. Alignment uses the conservative monotonic block-safe engine and leaves weak evidence unmatched rather than forcing a book position.

P1 Windows validation run: `34732299289`.

### Review Audio

Review decisions are durable per segment:

- `Pending`;
- `Assigned { destination, classification?, source = Automatic | Manual }`;
- `Excluded { reason, source }`.

`review.json` contains the current report and `review-draft.json` preserves decisions outside the disposable Review Audio stage directory. Manual decisions win over automatic Smart recomputation. Review cannot finish while any item remains Pending.

The reduced allocator supports navigation, audio preview/seek, transcript/timing/evidence context, bounded EPUB text candidates, bounded nearby image candidates for non-edge narration, explicit text assignment, manual Graphic Readout assignment, explicit exclusion, and manual Introduction/Credits preservation. Text assignment is revalidated against the nearest accepted alignment neighbors before materialization. Manual image assignment reruns bounded image discovery in core before persisting the destination, rejects edge narration and duplicate image ownership, and never treats a free-form UI path as authority.

Candidate discovery is cached per job + review item in the allocator so the 100 ms UI refresh loop does not repeatedly rescan the EPUB or leak candidates across books. Image discovery remains advisory: failure to discover image candidates does not erase otherwise-valid text choices.

Leading/trailing unmatched segments are marked as Introduction/Credits candidates and may receive bounded FFmpeg silence evidence. Silence is advisory and never by itself authorizes deletion. In Smart mode, anchored edge narration is conservatively preserved as supplemental Introduction/Credits pages; ReviewAll leaves those cases Pending. Smart does not auto-discard unmatched narration.

### Image evidence and Graphic Readout

Bounded image discovery reads the EPUB package/spine directly, including image-only XHTML pages that the text corpus may omit. Work is constrained by neighboring accepted alignment anchors, defaults to at most 12 nearby spine documents and 24 images, accepts only manifest-declared image resources, rejects missing/empty/resources over 25 MiB, and collects embedded `alt`, `title`, SVG `title`/`desc`/text evidence first.

Lazy image text evidence prefers embedded hints. Optional Tesseract is per-call fallback only; there is no permanent OCR setting/runtime requirement. OCR extracts only the selected bounded image, rechecks size, honors cancellation, uses TSV output, and returns normalized evidence only above conservative confidence/text bounds.

`review_image_matches` deterministically ranks candidate evidence against one unmatched transcript. It prefers embedded evidence, uses optional OCR only when needed, enforces phrase/coverage/similarity/distinctive-word bounds, and returns a recommendation only when the winner is strong and sufficiently separated from its runner-up. Weak or ambiguous evidence remains unresolved.

`apply_smart_graphic_readouts` wires that scorer into Smart review for pending **non-edge** items. It assigns only a strong unambiguous bounded image winner, records `GraphicReadout` with `Automatic` provenance, and refuses duplicate image ownership. ReviewAll never applies this automatic image decision.

`assign_manual_graphic_readout` provides the corresponding conservative manual path for unresolved/ambiguous non-edge narration. It reloads the current review item, reruns bounded image discovery, requires the exact current document/image candidate, rejects edge narration and duplicate image ownership, and records `GraphicReadout` with `Manual` provenance. The allocator exposes only discovered candidates rather than arbitrary EPUB paths.

Graphic Readout rendering is implemented. Build EPUB validates each image destination/classification, finds the real `<img>`/SVG image target, reuses or injects a durable fragment ID, and adds the narration as a native Media Overlay cue. Text and Graphic Readout cues on the same XHTML share one SMIL sequence ordered by audio time. Duplicate image targets and overlapping audio cues are hard build errors. Image-only XHTML is supported. Graphic Readout decisions stay out of effective text alignment materialization and are consumed directly from review data by the EPUB builder.

The end-to-end fixture `crates/storyteller-core/tests/graphic_readout.rs` verifies mixed text/image overlay behavior, durable image anchoring, audio-time ordering, final structural validation, and manual bounded-image rediscovery → Manual provenance persistence → Build EPUB → independent Validate.

Automatic Graphic Readout validation run `34826426511` passed:

- `cargo fmt --all -- --check`;
- `cargo clippy --workspace --all-targets -- -D warnings`;
- `cargo test --workspace`;
- `cargo build -p storyteller-ui`;
- aggregate validation gate.

Manual Graphic Readout validation used the same gate set. Run `34918305701` exposed one test-only variable-shadowing compile error in the new regression; the complete log showed Clippy/tests were blocked by that same error while the native Slint build was already green. After fixing that root cause, final run `34918789594` passed all four substantive gates and the aggregate gate.

### Introduction / Credits supplemental rendering

Introduction/Credits preservation generates real XHTML + SMIL pages before/after the chosen spine anchor, with manifest/spine/media-overlay relationships, real audiobook clip timing, and Media Overlay duration metadata. Manual and conservative Smart preservation share this path.

Relevant Windows validation runs:

- supplemental rendering `34738027167`;
- Smart edge preservation `34745516558`;
- supplemental/Smart end-to-end regression `34746062156`.

### Encode / Build EPUB / Validate

Encode creates the final Copy/Opus/AAC representation. Build EPUB consumes the effective reviewed text alignment plus supplemental and Graphic Readout review destinations. Validate independently reopens the candidate EPUB and audits package/SMIL/text-or-image/audio relationships, positive non-overlapping clip ranges, durations, duplicates, and mimetype rules before publication.

All generated SMIL sequences now include the EPUB Media Overlays `epub:textref` relationship back to their associated XHTML document. The internal validator requires that attribute on every generated `seq`, resolves it relative to the SMIL file, and rejects a target that does not match the package-associated XHTML. This was added after EPUBCheck exposed the missing relationship in the first standards-clean Graphic Readout fixture.

The builder semantic fingerprint was bumped when Graphic Readout output behavior landed so stale build checkpoints are not silently reused.

### EPUBCheck interoperability baseline

External conformance checking is development-only and supplements—rather than replaces—the internal publication validator. `.github/workflows/epubcheck-validation.yml` is manual-only and currently pins EPUBCheck 5.4.0. It downloads the official `epubcheck-5.4.0.zip`, verifies SHA-256 `33350c61038e71dfb3d45a76aed04bf5481e6d5500cb780f6e98db8bbd15a28c`, and runs EPUBCheck under Temurin Java 21. Java and EPUBCheck are **not** runtime dependencies of Storyteller Lite.

`crates/storyteller-core/examples/export_epubcheck_fixtures.rs` builds three deliberately standards-clean test books through the real Storyteller builder and internal validator:

- ordinary text Media Overlay;
- supplemental Introduction/Credits pages around a normal chapter;
- mixed text + Graphic Readout Media Overlay.

The exporter uses a valid navigation document, required package metadata, a valid tiny PNG, and a real tiny MP3 so external failures describe Storyteller output rather than deliberately fake test resources. Existing internal fixtures may still use synthetic bytes when their purpose is purely structural; do not indiscriminately point EPUBCheck at every unit-test EPUB.

Validation history for this slice:

- run `35064940210` exposed both rustfmt-only exporter wrapping and the real missing `seq epub:textref` conformance defect;
- run `35065707149` failed immediately in temporary patch-application scaffolding and did not exercise product code;
- final run `35065877026` passed formatting, strict core Clippy, all core tests, fixture export/internal validation, official EPUBCheck checksum verification, EPUBCheck on all three fixtures, and the aggregate gate.

### Validated resume and paused relaunch recovery

Worker startup now applies the existing resume rules instead of trusting in-memory Completed stages. It first invalidates stale semantic fingerprints, obtains the contiguous fingerprint resume plan, validates that plan against each stage's artifact manifest in the job workspace, truncates downstream checkpoints to the validated reusable prefix, and marks only that verified prefix Cached. A retry/relaunch therefore cannot reuse a missing, modified, or semantically stale artifact simply because an old `Job` snapshot still says that stage completed.

The durable relaunch layer persists only recoverable queue state: job identity, immutable source/output/settings fields, the previous recoverable status, and completed checkpoint fingerprints. It does **not** persist transient progress percentages, elapsed live metrics, terminal history, or a live worker object. The versioned snapshot is `queue-recovery.json` under the shared app-data root (`%LOCALAPPDATA%\Storyteller OneClick Lite` on Windows; temp-directory fallback only where persistent app data is unavailable).

Restore is intentionally conservative:

- Running → Waiting;
- Waiting → Waiting;
- NeedsReview → Waiting with checkpoints at/after Review Audio removed;
- Completed / Failed / Cancelled are not persisted;
- any recovered work forces the queue to Paused;
- the user must choose the existing `Resume queue` action before processing restarts.

Rewinding NeedsReview is deliberate. `review-draft.json` already preserves durable manual decisions outside the disposable Review Audio stage, so rerunning Review Audio can recover those decisions without treating an unresolved human-review boundary as implicitly accepted after an application restart.

Recovery parsing rejects unsupported snapshot versions, duplicate job IDs, invalid codec/bitrate/stage values, blank checkpoint fingerprints, non-strict stage ordering, and non-contiguous checkpoint prefixes. The UI bridge loads once and saves at a throttled one-second cadence rather than every 100 ms poll.

Validation history:

- resume preflight integration `19ecde9b5082393a9ccb056a3abe189bfa89393a`, core run `35067743420` green;
- relaunch recovery integration `8c0c3d35dff44e0d616077d627a3a4e1e5c478fe`, final Windows run `35068910791` green across formatting, strict workspace Clippy, all workspace tests, and native Slint build.

### Windows runtime storage and developer-test package

Owned mutable runtime data is no longer tied to the executable directory. `runtime_setup.rs` installs automatic FFmpeg/whisper/model downloads under `%LOCALAPPDATA%\Storyteller OneClick Lite\tools` / `models`, and discovery checks that managed location while retaining portable-adjacent tools, explicit environment variables, PATH, imported builds, and bounded legacy discovery. Integration commit: `234064e2a70f4fafbab7ee34be5bc5ffbc7fbc05`.

The manual Windows package is still a developer-test artifact, not a public installer/update channel. `.github/workflows/windows-build.yml` builds with `--locked`, emits `BUILD.json` with package version, commit, actual Rust host target, executable name, and SHA-256, independently verifies `SHA256SUMS.txt`, and rejects an unexpected package file set. Artifact name: `StoryTeller-Lite-Windows-x64-Developer-Test`. Package-provenance integration commit: `503ada36a0f000abf9dfd581f4941d6242f7654d`.

`crates/storyteller-ui/src/app_paths.rs` is now the single UI-side authority for the `Storyteller OneClick Lite` per-user root. Runtime setup, local whisper archive import, and relaunch recovery share it. Missing or empty `LOCALAPPDATA` is treated as unavailable rather than becoming a relative path; persistent runtime installation/import fails explicitly in that case, while recovery intentionally retains its temp fallback. Integration commit `b236c503b73fc2829ad8830d4084cd93cb0d1a22`; final Windows run `35076642104` passed patch/whitespace/rustfmt, strict `storyteller-ui` Clippy, UI tests, and native Slint build. Run `35076520019` failed only in temporary patch-count scaffolding before Rust and was fully inspected before the corrected retry.

For the earlier managed-runtime storage slice, the substantive gates in run `35074193551` passed; the workflow's final bookkeeping push was rejected only because the Actions token could not update a workflow file. Bookkeeping-only run `35075247777` then persisted the exact validated Rust/docs without recompiling.

## Extra Audio decision

`AudioReviewClassification::ExtraAudio` exists, but Lite currently has **no distinct Extra Audio destination/rendering rule**. Recovered legacy evidence documents an optional standalone audio-player page as one historical fallback, but explicitly treats that as a product/interoperability choice rather than a required Lite behavior. Do not invent a separate Extra Audio renderer merely for historical taxonomy compatibility. Add one only if a concrete product requirement and validation strategy justify it.

## P3 UI state — functionally complete

The main Slint UI now follows the intended Lite hierarchy for the supported 820×620 minimum window without recreating the historical editor:

- creation source pickers/options and active queue-another controls reflow below 900px;
- review is visually promoted to a dedicated `REVIEW AUDIO` mode, suppressing unrelated queue-another and processing noise while decisions are required;
- review content is locally scrollable at short window heights, and queue/recent is temporarily hidden during review so unresolved-audio decisions remain usable at the 620px minimum height;
- mixed bounded text/image destinations and assign/exclude-and-advance behavior are explicit;
- the seven-stage strip displays real per-stage elapsed time when available;
- queue/recent uses `ListView`, so unbounded history/waiting rows scroll locally and only visible delegates are instantiated;
- Settings keeps its header/back and bottom actions fixed while the runtime body scrolls, and its worker/runtime/action rows reflow below 900px;
- long top-level status text is bounded/elided rather than competing with the application title;
- only real backend-provided timing/backend/model/match/activity data is shown; no synthetic metrics were added.

P3 UI validation runs:

- review presentation: `34919543203`;
- stage elapsed timing: `34926648718`;
- responsive creation layout: `34927154367`;
- responsive active/review/queue layout: `34927928639`;
- dedicated review presentation: `34952813936`;
- queue/recent local scrolling: `34953863269`;
- Settings local scrolling: `35058804437`;
- compact review/settings/header polish: `35059503255`.

These UI-only slices were validated with the relevant native gate, `cargo build -p storyteller-ui`, rather than repeatedly spending full workspace test runs when no Rust/backend behavior changed. Keep the 820px minimum width unless real usage justifies and validates a narrower contract; lowering it is not required to complete P3.

## Immediate implementation order

1. Treat P2 and P3 as functionally complete unless real books or real window use expose a narrowly scoped regression.
2. Keep the internal validator + manual EPUBCheck baseline intact; new output/rendering paths should extend representative external fixtures when appropriate rather than weakening either gate.
3. Exercise the exported text/supplemental/Graphic Readout fixtures in representative reading systems and record reader-specific limitations separately from EPUBCheck conformance.
4. Exercise validated resume plus explicit paused relaunch through developer-test/installed-like launch conditions, including Running/Waiting recovery and NeedsReview rewind. Do not weaken the explicit Resume queue contract.
5. Preserve the per-user runtime root and the verified `BUILD.json`/SHA-256 developer-test package contract. Do not invent a public installer or auto-update channel without a concrete distribution requirement.
6. Do not add a distinct Extra Audio renderer unless a real product/output contract emerges, and skip installer archaeology unless a live Lite behavior is genuinely ambiguous.
7. Benchmark the Automatic recommendation and manual 1–16 Whistle workers on representative CPUs. The recommendation is a conservative starting heuristic; the pinned Whistle engine has no GPU backend.

## Recovered invariants worth preserving

- Human/manual decisions are explicit and durable.
- Destinations are bounded and validated; the UI never supplies arbitrary EPUB paths as authority.
- One audio interval must not be ambiguously owned twice.
- Weak/ambiguous evidence remains Pending rather than being forced.
- Resume trusts only the contiguous checkpoint prefix whose semantic fingerprints and stage artifacts still validate.
- Relaunch never silently resumes processing; recovered work returns paused and requires explicit user action.
- Owned mutable runtimes live in per-user application data; a packaged executable must not require its own directory to be writable.
- Final output is independently audited after review decisions are applied.
- External EPUBCheck is an interoperability development gate, not a substitute for deterministic internal validation before publication.
- Historical OCR/scoring thresholds are test vectors, not permanent product constants.
- The recovered GPL/Sigil-derived helper is behavioral evidence unless licensing for direct reuse is deliberately resolved.

## Engineering migration rule

Preserve old behavior/evidence until replacement behavior is implemented and regression-covered.

> **Replace → regression-test → delete. Never delete → hope we remembered everything.**

## Optional Whisper GPU implementation

Settings selects Whistle CPU or Whisper Turbo NVIDIA GPU for newly queued books. Recovery schema 3 saves the typed backend/model/worker count; schema 2 remains Whistle, and schema 1 retains the existing legacy-to-Whistle migration. GPU jobs always use one worker. The runtime is optional and pinned to whisper.cpp b5130 / v1.9.4 and large-v3-turbo-q5_0, with archive, executable/DLL and model verification. Setup scans the first PCI-ordered NVIDIA GPU and free VRAM in the background. The app requires 4 GiB free as a conservative initial policy, refuses custom CUDA visibility mapping, and reconfirms real CUDA backend initialization and CUDA model-weight allocation during each invocation. Missing/incompatible GPU initialization stops CPU fallback and leaves the saved backend unchanged.

The merged PR #31 baseline reloads the native model once per bounded chunk; PR #32 reduces Whisper reloads to one per group of at most eight chunks. Whole-book residency, concurrent GPU inference, multiple-GPU scheduling, AMD/Intel/Vulkan packages and a measured backend recommendation remain future work. Native CPU-hosted checks with the pinned Turbo Q5 model validate the JSON adapter and fallback rejection; they cannot establish Turbo GPU throughput, memory peak or full-book accuracy. Run the hardware helper in RUNTIME.md on a compatible GPU before claiming performance or offload acceptance. The user authorized PR #31 integration, which is now complete. No rebuilt stable release is published; the v0.2.0-beta.1 pre-release is hardware-testing evidence only.

## Contextual input work

PR #33, merged on top of PR #32, adds backend-specific input sizing, bounded audio context and timed-word reconciliation. Whistle keeps its 30-second engine cap; Whisper uses five-minute ownership targets and 307.5-second application-bounded inputs, sharing one model across up to eight files. Adapter profiles change to Whistle v3 and Whisper v2, so old Analyze/Align/Review caches are not reused under new recognition semantics.

[PR #33](https://github.com/skypie0102/storyteller-lite/pull/33) is validated by Windows checkpoint [37249921451](https://github.com/skypie0102/storyteller-lite/actions/runs/37249921451), source `12c697890345d1d25ab3a36d897574de444f7e67`. Formatting, strict locked core/application lint and all 195 tests passed. Real Whistle Automatic/135-second/six-worker/silence and forced word-cut checks passed. Native Turbo full token words and forced-cut reconciliation passed on CPU; it accepted one 35-second file with later word times, reused one model for each paired group, and stopped GPU fallback across the two larger inputs planned for 335 seconds. The ZIP digest, per-input JSON hashes, model loads, source coverage and temporary cleanup were inspected and retained in [contextual-inputs.json](runtime-validation/contextual-inputs.json). The captured native tail case is retained as a parser regression fixture. Temporary CI is removed; final cleanup changes documentation/evidence only. Actual NVIDIA throughput/VRAM/progress latency and representative full-book/reader acceptance remain open.

## Live Whisper progress work

PR #34, merged on top of PR #33, maps live pinned stderr decoder progress to owned audio and caps it below 100% pending final Analyze completion. JSON/CUDA acceptance remains all-or-nothing for each group; narrator stdout is excluded from progress and GPU diagnostics. The progress DTO adds an optional native-input measurement, so existing activity text updates even when a whole-book integer percentage is unchanged. Public configuration, Slint code, recognition cache profiles and saved settings remain unchanged.

Final Windows [checkpoint 37278920610](https://github.com/skypie0102/storyteller-lite/actions/runs/37278920610), source `061a4263e3b4615411ce4128ee8653cb7a01c548`, passed formatting, strict locked core/application Clippy and all 204 tests, including the two-hour rounding case and cancellation/observer failure before an owned process can finish. Native [checkpoint 37277637190](https://github.com/skypie0102/storyteller-lite/actions/runs/37277637190), source `64076313f362a2c11c53bcc8fc9d89e871a61f51`, passed the same earlier checks (203 tests), actual pinned Whisper/Whistle, one-load paired outputs, forced word cuts, a 35-second input and stopped GPU fallback/cleanup. A real 82% decoder update was observed 41.61 seconds before the long input finished on CPU; that interval proves live delivery, not GPU throughput. Native protocol, adapter arguments/parsers/diagnostics and native helpers/scripts are unchanged by the final activity addition. Full logs, guard outcomes, artifact CRC/SHA, paired native JSON, plans, word counts and cleanup were inspected; [whisper-progress.json](runtime-validation/whisper-progress.json) retains exact provenance. Temporary CI is removed after validation, with compiled source unchanged. Actual NVIDIA, representative full books, packaging and reader acceptance remain open.
