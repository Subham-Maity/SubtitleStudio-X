# Changelog

All notable changes to **SubtitleStudio X** are documented in this file.

## [0.2.4] - 2026-12-22

### What's New in v0.2.4
- **No more skipped speech:** Extract & Translate now sends Whisper one speech chunk at a time (at most 28 s, split at the quietest moment, grouped from the speech detector's regions). Decoding a whole video in one pass let Whisper jump its timestamp inside a 30 s window and silently drop up to ~26 s of speech; on a 64 s test reel almost half the content was missing.
- **Repeat filter no longer drops real lines:** duplicate detection now compares consecutive word pairs instead of single words, and needs a real time overlap beyond the cue padding, so common words like कि / है / ये can't make two different lines look identical.

## [0.2.3] - 2026-12-21

### What's New in v0.2.3
- **Extract & Translate setup in 3 clear steps:** (1) check your models, with Ready / Not downloaded / No API key status and a plain explanation of what each model does; (2) pick what you want from 5 highlighted templates (English text files, English subtitles, Hinglish subtitles, Everything, 100% offline) or Custom; (3) choose files and where to save.
- **Every setting explained:** each option in Custom and in Settings → AI now has a one-line description in plain words.
- **Start is blocked with a clear reason** when the speech model is not downloaded, or when English is requested without a translator that can produce English, instead of silently writing Hindi into "English" files.
- **Picked files are always listed,** even when an older job is on screen, with a × button per file and Clear all. Finished jobs can be closed.

## [0.2.2] - 2026-12-21

### What's New in v0.2.2
- **Fixed garbled Hindi before translation:** Whisper splits each Devanagari letter across several byte-level tokens, and words were decoded token by token, so every Hindi line reached the translator full of `�` characters and the English was guessed. Words are now built from raw bytes and decoded once complete.
- **Removed duplicated lines:** a cue that overlaps the following cues in time and mostly repeats their words (Whisper's compressed "preview" of upcoming speech) is dropped.
- **Translations stay on their own line:** the batch prompt now forbids moving or merging meaning between ids, so short fragments no longer pull in the next line's text.

## [0.2.1] - 2026-12-20

### What's New in v0.2.1
- **Pinned Vulkan SDK `1.4.363.0` in CI & Release:** Avoids a `glslc` regression in Vulkan SDK `1.4.370.0` that dropped `ggml-vulkan` `set_rows *_rte` shaders (`whisper-rs-sys 0.15`), fixing `LNK2001` link errors on Windows and matching the SDK across Linux and Windows builds.

## [0.2.0] - 2026-12-20

### What's New in v0.2.0
- **Unified Extract & Translate Workspace:** Replaced separate multi-clip and folder tabs with one durable SQLite-backed job engine (`jobs`, `job_items`, `job_segments`, `translation_cache`) supporting pause, resume, cancel, retry, re-export without re-transcription, and live progress surviving tab switches and restarts.
- **Audio Cleanup, VAD & Hallucination Guards:** Added FFmpeg music-reduction pre-filtering (`highpass`/`lowpass`/`afftdn`/`dynaudnorm`), built-in adaptive speech VAD, multi-window language voting, Whisper decoding guards (`suppress_nst`, thresholds, temperature fallback), n-gram repetition loop collapsing, and truthful `Skipped` status for silent/no-audio clips.
- **Sentence-Aware Segmentation & Multi-Format Export:** Added deterministic sentence-aware cue segmentation and writers for `.srt`, `.vtt`, `.ass`, `.txt` (timed/clean), and `.json` with collision-safe stems, merged masters, and `<output>/.ssx-manifest.json`.
- **Local & Cloud AI Providers + OS Keyring Security:** Added provider catalog, 20-language registry, auto-suggest, pre-flight cost/ETA estimates, OpenAI-compatible/Gemini/Anthropic/Groq/Ollama/LM Studio adapters, JSON batch translation with SHA-256 caching, deterministic Devanagari-to-Roman Hinglish fallback, OS credential store (`keyring`) secret handling with redaction, and tightened Tauri CSP.
- **Settings → AI & Preview Drawer:** Split AI configuration across **Subtitles**, **Extract & Translate**, **Model Library** (including `large-v3`, `medium`, and `silero-vad`), and **API Keys**, plus an in-app synced video preview drawer with track switching and inline segment editing.

## [0.1.2] - 2026-11-26

### What's New in v0.1.2
- **Portable Whisper CPU Instruction Set:** Built `whisper.cpp` / `ggml` with `GGML_NATIVE=OFF` (SSE4.2 + AVX baseline, AVX-512 / AVX2 disabled) in CI and Release workflows, fixing `0xc000001d` (`STATUS_ILLEGAL_INSTRUCTION`) crashes on CPUs without AVX-512 while preserving full Vulkan/Metal GPU acceleration.
- **Startup Interrupted-Job Recovery:** Automatically resets stale `EXTRACTING_AUDIO` and `TRANSCRIBING` database statuses left by unexpected exits back to `UPLOADED` or `TRANSCRIBED` on launch so projects never remain stuck at 10%.
- **Reliable Stop & Clear:** Added stopping feedback, guarded trailing Whisper segment progress events after cancellation, and synchronized React Query cache invalidation across both Home and Editor views.

## [0.1.1] - 2026-11-25

### What's New in v0.1.1
- **Motion & Glass Studio UI Upgrade:** Added spring-driven navigation pill transitions (`layoutId`), `AnimatePresence` route and modal choreography, atmospheric glass surfaces, reactive dropzone aura, staggered project cards, and a `scaleX` spring progress bar with full `prefers-reduced-motion` support.
- **Cross-Platform Packaging & Linux Stability:** Gated Linux hardware decode probing to prevent `libva-drm.so.2` aborts on headless/CPU systems, standardized absolute `CARGO_TARGET_DIR` paths in CI/Release, and cleaned up Linux `.deb` and `.AppImage` release artifact naming.
- **Documentation Polish:** Refined `README.md` formatting and troubleshooting notes.

## [0.1.0] - 2026-11-25

### What's New in v0.1.0 (Initial Native Release)
- **Complete Rust Core Rewrite:** Replaced the multi-process Node/NestJS/Redis/Postgres/Python stack with a single native Tauri 2 desktop binary backed by `studio_core` and `subtitle_render` plus embedded SQLite (`WAL` mode).
- **Single Deterministic Renderer (`subtitle_render`):** Powered by `skia-safe` + HarfBuzz text shaping (`AlphaType::Unpremul` RGBA8888) for identical pixel parity (`diff == 0`) between live canvas preview (`requestVideoFrameCallback`) and exported MP4/MOV video.
- **Full Animation, Effect & Multilingual Engine:**
  - 9 entrance animations (`none`, `fade`, `pop`, `slide-up`, `zoom`, `typewriter`, `word-reveal`, `bounce`, `blur-in`) and 2 exits (`fade-out`, `slide-down`) with closed-form `linear`, `cubic`, `back`, `elastic`, and `spring` easings.
  - Index-accurate karaoke modes (`highlight-current-word`, `progressive-fill`, `pop-current`) that avoid text-collision bugs on repeated words.
  - True clip/mask `inside`/`outside`/`center` strokes, Gaussian shadow/glow, linear gradients, rounded background boxes, rotation, per-cue colors, and uppercase transforms.
  - Cross-platform shaping for English, Hindi (Devanagari & Roman Hinglish), Urdu/RTL, and color emoji plus `notify` live custom font hot-reload.
- **Offline Whisper GPU + CPU Fallback (`whisper-rs`):**
  - Vulkan GPU acceleration on Windows/Linux (delay-loaded on Windows so GPU-less PCs launch safely and fall back to CPU), Metal GPU support on macOS, and explicit VRAM reclaim before export.
  - On-demand GGML model downloads (`large-v3-turbo`, `large-v3-turbo-q5_0`, `small`, `base`) with streaming progress UI.
- **Direct FFmpeg Pipeline & Multi-GPU Detection:**
  - 1-frame hardware encoder auto-detection (`h264_nvenc` / `hevc_nvenc`, `h264_amf` / `hevc_amf`, `h264_qsv` / `hevc_qsv`, `h264_videotoolbox` / `hevc_videotoolbox`, CPU `libx264` / `libx265` fallback).
  - Bounded-channel pipelined RGBA frame streaming, Captions-Only mode, SRT/TXT export & batch timeline merge, and folder batch translate (`index.json` resume).
- **UI & Packaging:** Rebranded to **SubtitleStudio X** with dark theme, floating toolbar, interactive DOM handles, batch queue telemetry, author attribution links in the navbar, MIT license, and multi-OS CI/Release GitHub Actions workflows.

