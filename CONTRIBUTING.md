# Contributing to TINVO

Thanks for helping. These rules keep TINVO small, fast and correct.

Author: 𝓐.𝓒.𝓑

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md). Security problems go through a private report, not an issue or a pull request: see [SECURITY.md](SECURITY.md).

## Ground rules

- **No third-party crates.** Use only `std` and direct FFI to operating-system APIs. A pull request that adds a dependency will not be merged. Write the piece you need, with tests.
- **The audio thread is sacred.** Code reachable from `Engine::process` must not allocate or free memory, block, do I/O or panic on valid input, nor take a lock other than a try-lock that fails at once (as the MIDI mailboxes do). Size everything when the engine is built.
- **Every document change is an `Edit`.** New features that change the project go through `Project::apply`, need an inverse in `Project::inverse`, and must round-trip through the `.tvo` format. The exceptions are what the history stores whole before and after a step (`Meta` in `app.rs`: track names, sample paths and sampler zones, audio clips and takes, group names, song markers, the scale, MIDI knobs, plugin states): change those through the same helpers the editor uses (`App::meta` and a `Change`), so undo restores them.
- **Do not break old files.** Format 24 is frozen: a change to what a project stores needs a new `FORMAT_VERSION`. Formats 1–24 must keep loading. Add new instrument parameters at the end of the list.
- **Prove it.** New behaviour comes with tests that would fail without the change. DSP claims (pitch, timing, frequency response) are measured in tests, not assumed.

## Before you open a pull request

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test --release
```

`cargo test` includes `tests/realtime.rs`, which counts every allocation, reallocation and free made while the engine renders, while it takes edits, live notes, samples and clips (in memory and streamed) and starts and stops takes, and while input and MIDI are read. It must stay at zero; on a failure it prints where the allocation happened.

If you changed anything the engine runs, run `tinvo bench --check` in release mode: it prints each scenario's cost per callback against its time budget. CI also counts the instructions each scenario takes with Valgrind's cachegrind, on x86-64 Linux, against `bench/instructions.txt`, and fails beyond 10 % over. If a change makes rendering costlier on purpose, run `tinvo bench --instructions bench/instructions.txt` there (the CI log shows the same output), copy the measured lines into the file, and say why in the pull request. The counts depend on the compiler, so a new stable Rust can move them too.

If you changed the project format, the WAV reader or the slicer, the edit model, the MIDI file reader or the SFZ reader, run `tinvo fuzz project`, `tinvo fuzz wav`, `tinvo fuzz edits`, `tinvo fuzz midi` or `tinvo fuzz sfz` for a few minutes (each runs 60 s by default; `--seconds N` for longer). A failing input is saved, and `tinvo fuzz TARGET --check FILE` replays it.

`cargo test` also plays the user's guide (`tests/guide.rs`): every key a page of `docs/guide` tells the reader to press goes to a real editor, and every screen it shows must be the one the editor draws. A change to what the editor shows or how its keys work can fail it. If the guide is still right, `TINVO_UPDATE_GUIDE=1 cargo test --test guide` draws its screens anew; read the diff, and change the text around them where it no longer says what the screens show.

A new editor key is an `Action` in `src/keymap.rs`, with its context and default keys, and a new colour is a `Role` in `src/theme.rs`, with a style for each built-in theme (a test computes the contrast of the two with colours of their own). The handlers and drawing use these, never a key code or a colour directly, so the settings file and the key list pick them up. The keymap's tests fail if a default key clashes with another in the same view. Something new the mouse should reach is a `Target` in `src/app.rs`: the code that draws it records where (`App::hit`), and `click` or `wheel` says what it does, through the same functions as its keys.

An `unsafe` block says why it is sound in a `// SAFETY:` comment right above it, or Clippy fails. CI runs the lock-free queues' tests (`src/rt`) under Miri, and the CLAP, ALSA and JACK tests under Valgrind's memcheck, on Linux. A path that a file names (a project's sample, an SFZ's include) is opened through `sample::open_plain`, or checked with `servers::refusal` before anything touches it.

If you changed an audio backend, run `tinvo probe` on that platform and say in the pull request what you tested on. Clippy for other platforms can be run with `--target x86_64-unknown-linux-gnu` or `--target aarch64-apple-darwin` once the target is installed with `rustup target add`.

## Releasing

A release is a pull request that sets the version in `Cargo.toml` and dates its section in `CHANGELOG.md`; the release workflow (`.github/workflows/release.yml`) builds and tries the downloads on it. Once it is merged, the tag `vVERSION` on `main` makes the workflow build them again and publish the GitHub release with the changelog's section as its notes.

The package managers follow once the release is out:

- **Homebrew:** [IACBI/homebrew-tap](https://github.com/IACBI/homebrew-tap) looks for a release once a day, tests the new formula on macOS and Linux and publishes it if that passes. Start it at once with `gh workflow run update.yml -R IACBI/homebrew-tap`, and see that the run is green. GitHub turns the daily run off after 60 days without a commit there; `gh workflow enable update.yml -R IACBI/homebrew-tap` turns it on again.
- **winget** (once `IACBI.TINVO` is in the community repository): copy the package's last folder in [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) to `manifests/i/IACBI/TINVO/VERSION`, then set the version, URLs, nested paths, `InstallerSha256` (from the release's `SHA256SUMS`), `ReleaseDate` and `ReleaseNotesUrl`. Check it with `winget validate --manifest FOLDER`, try it with that repository's `Tools/SandboxTest.ps1`, and open a pull request with that one version.

## Style

- Comments explain *why*, not *what*. Public items get doc comments.
- Keep functions small enough to test on their own. The `App` state machine is unit-tested without a terminal; keep it that way.
- Update `CHANGELOG.md` under `[Unreleased]`, the docs in `docs/` if the design changes, and the guide in `docs/guide` if what a user does changes.
