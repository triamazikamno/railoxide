# RailOxide release integrity

The [macOS](../.github/workflows/macos-release.yml), [Windows](../.github/workflows/windows-release.yml)
and [Flatpak](../.github/workflows/flatpak-release.yml) workflows check that the
release tag matches the wallet version and points to a commit on `main`.

## Offline builds

Preparation runs online. Cargo checks registry packages and Git revisions against
`Cargo.lock`. Native builds use the workspace Rust version and trust the
[rustup distribution manifest](https://rust-lang.github.io/rustup/security.html)
fetched over HTTPS for component hashes. The build also trusts the runner image,
SDK and platform tools. CI verifies the pinned wasm-bindgen archive by SHA-256.

Release builds start with fresh compiler caches. Before compiling, each job
checks that the build process and its children cannot connect to a reachable
external address. A failed or inconclusive check stops the build.

- [macOS](build-wallet-macos.md#build-a-release-dmg-offline) uses a network sandbox through ad-hoc app signing and DMG creation.
- [Windows](build-wallet-windows.md#build-a-release-zip-offline) blocks outbound traffic for a temporary build account, including direct DNS packets. The system DNS Client can still resolve names on its behalf.
- [Flatpak](flatpak.md) builds both variants in isolated network namespaces on x86_64 and aarch64. The installed wallet retains network access.

## Release assets

Only the protected publication jobs receive the release signing key. They sign
the checksum files after the corresponding builds pass. The Flatpak publisher
requires both architectures and signs and exports the prepared repositories
without rebuilding the wallet. Pull requests and manual runs cannot publish releases.

| Publisher | Assets |
| --- | --- |
| Flatpak | `RailOxide-<TAG>-x86_64.flatpak`, `RailOxide-<TAG>-no-hardware-x86_64.flatpak`, `RailOxide-<TAG>-aarch64.flatpak`, `RailOxide-<TAG>-no-hardware-aarch64.flatpak`, `RailOxide-<TAG>-build-provenance.tar.gz`, `SHA256SUMS`, `SHA256SUMS.asc` |
| macOS | `RailOxide-<TAG>-macos-arm64.dmg`, `RailOxide-<TAG>-macos-SHA256SUMS`, `RailOxide-<TAG>-macos-SHA256SUMS.asc` |
| Windows | `RailOxide-<TAG>-windows-x64.zip`, `RailOxide-<TAG>-windows-SHA256SUMS`, `RailOxide-<TAG>-windows-SHA256SUMS.asc` |

Each `.asc` is a detached signature for the checksum file of the same name
without the suffix. Verify that signature with the [release public key](https://triamazikamno.github.io/railoxide/flatpak/flatpak-release-public.gpg),
then compare the downloaded file with its signed SHA-256 digest. The
[macOS](install-macos.md#download-the-dmg-manually) and
[Windows](install-windows.md#download-the-zip-manually) guides include the commands.

The native Actions summaries and `build-provenance.json` artifacts record the
source commit, toolchain, runner image and package digest. The Flatpak provenance
archive includes the source commit, build manifests and toolchain inputs.
