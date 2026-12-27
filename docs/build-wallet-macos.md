This guide builds the RailOxide desktop wallet binary from source on macOS with Ledger and Trezor support enabled.

You need Apple Command Line Tools, Rust, and Git. The wallet uses Metal GPU acceleration and does not require full Xcode.

## Install Command Line Tools

Install Apple's Command Line Tools first.

```bash
xcode-select --install
```

Verify the tools are active:

```bash
xcode-select -p
git --version
clang --version
```

`xcode-select -p` should report `/Library/Developer/CommandLineTools` or a full Xcode developer directory.

## Install Rust 1.100.1

If Rust 1.100.1+ is not installed, install it with `rustup`:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
  sh -s -- -y --default-toolchain 1.100.1
. "$HOME/.cargo/env"
rustc --version
cargo --version
```

Both version commands should report `1.100.1` or higher.

## Clone the repository

```bash
git clone https://github.com/triamazikamno/railoxide.git
cd railoxide
```

## Build with hardware wallet support

Build the optimized release binary:

```bash
cargo build --release -p wallet --features hardware
```

The wallet binary is written to:

```bash
target/release/wallet
```

View the available command-line options:

```bash
./target/release/wallet --help
```

Run the wallet:

```bash
./target/release/wallet
```

To store wallet data in a custom location:

```bash
./target/release/wallet --db-path "$HOME/RailOxideData"
```

## Profile Rust heap memory

The optional `heap-profiling` feature replaces the Rust global allocator with a
profiling-enabled jemalloc build. It is intended only for local profiling and is
not enabled by default in release or packaged wallet builds.

Build the unstripped profiling binary with frame pointers:

```bash
RUSTFLAGS="-C force-frame-pointers=yes" \
  cargo build --profile profiling -p wallet --features heap-profiling
```

Run `target/profiling/wallet`, wait until the wallet reaches the state to
inspect, then press `Command-Option-Shift-H`. The wallet writes a sampled heap
profile to the macOS per-user temporary directory and logs the exact path.
Profiling builds also log each GPUI asset cache miss with its source path,
encoded size, format, and SVG intrinsic dimensions when present. Each heap dump
log also reports jemalloc's live allocated, active, resident, and retained byte
counts for comparison with the process footprint.

Install `jeprof` and the Rust stack-processing tools if needed:

```bash
brew install jemalloc
cargo install rustfilt inferno
```

Generate a Rust-demangled heap flamegraph using the same unstripped executable.
The script rebases wallet addresses from the runtime Mach-O mapping so `jeprof`
does not assign symbols using unadjusted macOS ASLR addresses:

```bash
PROFILE_PATH="dump.heap"
scripts/render-wallet-heap-profile \
  --profile "$PROFILE_PATH" \
  --binary target/profiling/wallet \
  --output /tmp/railoxide-heap.svg
```

## Package a macOS app

The packaging script builds and embeds the browser extension, then builds the wallet
with hardware support and creates a macOS app and DMG. The script ad-hoc signs the app
by default. Prepare Python 3, the WASM target, and the pinned wasm-bindgen helper first:

```bash
rustup target add wasm32-unknown-unknown
python3 scripts/install-browser-extension-tools.py target/browser-extension-tools
export PATH="$PWD/target/browser-extension-tools/bin:$PATH"
scripts/package-wallet-macos
```

The source installer performs this setup automatically. If selecting a different
compiler with `CARGO_TOOLCHAIN`, install the WASM target for that toolchain as well.

The native wallet build uses `--locked`, so it fails if `Cargo.lock` is out of date.

The packaged app and DMG are written to:

```bash
target/macos/RailOxide.app
target/macos/RailOxide.dmg
```

The bundle's `CFBundleShortVersionString` and `CFBundleVersion` carry the wallet
version as `MAJOR.MINOR.PATCH`, so `0.2.0-beta.10` becomes `0.2.0`. The app itself
shows the full version.

Hardware builds link libusb statically, so you do not need Homebrew's libusb. The
app ships libusb's LGPL-2.1 license text in `Contents/Resources`. liblzma, used by
the built-in Tor client, is also linked statically, so Homebrew's xz is not needed.

### Release packaging

Release builds run on Apple Silicon with a macOS floor:

```bash
MACOS_MINIMUM_VERSION=15.0 scripts/package-wallet-macos
```

This sets `MACOSX_DEPLOYMENT_TARGET` for the native build and writes the same
value to `LSMinimumSystemVersion`. Before signing, the script checks that the
binary is arm64 only, that its Mach-O minimum OS matches the floor, and that the
app links only libraries supplied by macOS. It then writes the release assets:

```bash
target/macos/release/RailOxide-v<VERSION>-macos-arm64.dmg
target/macos/release/RailOxide-v<VERSION>-macos-SHA256SUMS
```

Without `MACOS_MINIMUM_VERSION`, source installs keep the checked-in 13.0
`LSMinimumSystemVersion` and set no deployment target.

### Build a release DMG offline

Use a fresh checkout and a new shell on Apple Silicon. While online, install the
workspace toolchain and checksum-verified wasm-bindgen, then prepare an empty
Cargo home for native, host and WASM dependencies.

```bash
export CARGO_TOOLCHAIN="$(sed -n 's/^rust-version = "\([0-9.]*\)"$/\1/p' Cargo.toml)"
rustup toolchain install "$CARGO_TOOLCHAIN" --profile minimal --target wasm32-unknown-unknown
python3 scripts/install-browser-extension-tools.py target/browser-extension-tools
export PATH="$PWD/target/browser-extension-tools/bin:$PATH"
export CARGO_HOME="$(mktemp -d)"
python3 dev/release/prepare.py aarch64-apple-darwin
```

Preparation checks locked metadata offline and makes the locked GPUI source
available to the Apple shader build. After preparation succeeds, disconnect
and run the package command in the same shell.

```bash
CARGO_NET_OFFLINE=true MACOS_MINIMUM_VERSION=15.0 scripts/package-wallet-macos
```

For a [release comparison](releasing.md#rebuild-the-tag), use a clean shell
without custom compiler flags. Compare the ad-hoc signed executable inside
the mounted DMG separately from the image. APFS volume IDs and creation
times can change even when every application file matches.

The offline setting applies to Cargo. [Release CI](releasing.md#offline-builds)
also runs the package script and its children inside a network sandbox.

## Troubleshooting

If `cargo` is not found after installing Rust, load rustup's environment:

```bash
. "$HOME/.cargo/env"
```
