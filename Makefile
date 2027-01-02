# One command surface for contributors and CI: plain `make` installs Placemat, `make run` opens a
# dev build, and `make check` is the full merge gate.
CARGO ?= cargo
# Build jobs for run and package, low enough to leave room for other work on the machine.
JOBS ?= 4
# Extra cargo flags for the lint and test targets; CI passes `LOCKED=--locked` so a stale
# Cargo.lock fails the gate, while a local `make check` may still refresh the lock.
LOCKED :=

.DEFAULT_GOAL := install
.PHONY: run install uninstall check advisories fmt fmt-check lint test pilot-check pilot-check-ci pilot-perf pilot-gpu core-perf app-perf icons-check notices-check script-test package clean workflows-lint windows-check

run:
	CARGO_BUILD_JOBS="$(JOBS)" $(CARGO) run -p placemat-app

# The placemat-app and placemat binaries through cargo install, plus a desktop entry and icons on
# Linux.
# PREFIX becomes cargo's --root.
install:
	CARGO="$(CARGO)" JOBS="$(JOBS)" PLACEMAT_PREFIX="$(PREFIX)" scripts/install.sh install

uninstall:
	CARGO="$(CARGO)" PLACEMAT_PREFIX="$(PREFIX)" scripts/install.sh uninstall

check: advisories fmt-check lint test

# RustSec advisories and yanked crates in both lockfiles, policy in deny.toml. It fetches the
# advisory database each run, so it needs the network and fails loudly when the fetch fails.
advisories:
	$(CARGO) deny check advisories
	$(CARGO) deny $(PILOT) check advisories

fmt:
	$(CARGO) fmt
	$(CARGO) fmt $(PILOT)

fmt-check:
	$(CARGO) fmt --check

lint:
	$(CARGO) clippy $(LOCKED) --workspace --all-targets --all-features -- -Dwarnings

# Unit tests never open a window, so the display variables go.
# The xtask graph test reads every target's crates offline, so they are fetched first.
test:
	$(CARGO) fetch $(LOCKED)
	env -u WAYLAND_DISPLAY -u DISPLAY $(CARGO) test $(LOCKED) --workspace

# The pilot package sits outside the workspace, with its own lock, so the gate never builds it.
PILOT := --manifest-path tools/placemat-pilot/Cargo.toml
# CI runs the scenarios lavapipe can bound; the local gate adds the ignored board scenarios,
# which need a real GPU, and the ignored crash, recovery and question scenarios, which need a
# session window. The ignored perf scenario stays with pilot-perf. Neither may build the gpu-stats
# feature, so clippy names no features.
pilot-check-ci:
	$(CARGO) fmt --check $(PILOT)
	$(CARGO) clippy $(LOCKED) $(PILOT) --all-targets -- -Dwarnings
	$(CARGO) build $(LOCKED) -p placemat-app --bin placemat-app --profile timing
	$(CARGO) build $(LOCKED) -p placemat-cli --bin placemat
	env -u WAYLAND_DISPLAY -u DISPLAY $(CARGO) test $(LOCKED) $(PILOT) -- --show-output

pilot-check: pilot-check-ci
	env -u WAYLAND_DISPLAY -u DISPLAY $(CARGO) test $(LOCKED) $(PILOT) --test board --test crash --test recovery --test question -- --ignored --show-output

# Frame cost and GPU memory of the board canvas on this machine's GPU, never in CI: the timing
# app for the session step, then both ignored perf scenarios; only the frame one has a gate.
pilot-perf:
	$(CARGO) build $(LOCKED) -p placemat-app --bin placemat-app --profile timing
	env -u WAYLAND_DISPLAY -u DISPLAY $(CARGO) test $(LOCKED) $(PILOT) --test perf -- --ignored --nocapture

# GPU time and fragment counts of the perf boards on this machine's GPU, never in CI. Recording
# GPU queries from several test threads crashed the NVIDIA driver, so the test runs on one.
# GPU_FILTER names the test to run: the calibration, unless given another.
GPU_FILTER ?= board_gpu_calibration
pilot-gpu:
	$(CARGO) clippy $(LOCKED) $(PILOT) --all-targets --features gpu-stats -- -Dwarnings
	env -u WAYLAND_DISPLAY -u DISPLAY $(CARGO) test $(LOCKED) $(PILOT) --features gpu-stats --test gpu -- --ignored --nocapture --test-threads=1 $(GPU_FILTER)

# The scene's scan benchmark, timed in release on this machine and never in CI.
core-perf:
	env -u WAYLAND_DISPLAY -u DISPLAY $(CARGO) test $(LOCKED) --release -p placemat-core --test scene scan_benchmark -- --ignored --nocapture

# The board canvas's CPU frame phases on the perf boards, timed in release on this machine and
# never in CI; `total` is plan + build + bin + append, `feed` a no-stroke control.
app-perf:
	env -u WAYLAND_DISPLAY -u DISPLAY $(CARGO) test $(LOCKED) --release -p placemat-app --lib bench_frame_phases -- --ignored --nocapture

icons-check:
	$(CARGO) xtask icons --check

# cargo-about runs --offline, so fetch first: a fresh CI checkout has no crate sources yet.
notices-check:
	$(CARGO) fetch --locked
	$(CARGO) xtask notices --check

# Every bash suite under scripts/tests, each in its own bash so one cannot leak state into the next.
script-test:
	@set -e; for t in scripts/tests/*-test.sh; do echo "== $$t"; bash "$$t"; done

# Linux .deb and AppImage, each verified, in target/dist/linux.
package:
	CARGO="$(CARGO)" CARGO_BUILD_JOBS="$(JOBS)" scripts/package-linux.sh

clean:
	$(CARGO) clean

workflows-lint:
	scripts/actionlint.sh

# Lint the Windows-only (cfg(not(unix))) code of the core and the command line from Linux. The GUI crates need
# mingw's windres, so CI's Windows job, which runs on every pull request, compiles and
# tests them. Needs the x86_64-pc-windows-gnu target and a mingw C compiler for ring.
windows-check:
	$(CARGO) clippy $(LOCKED) -p placemat-core -p placemat-cli -p placemat-mcp --all-targets --all-features --target x86_64-pc-windows-gnu -- -Dwarnings
