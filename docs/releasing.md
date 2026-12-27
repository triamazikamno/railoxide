# RailOxide release integrity

To install RailOxide, follow the [macOS](install-macos.md),
[Windows](install-windows.md) or [Flatpak](flatpak.md) guide.

To check whether you can reproduce a release from source, first
[verify the download](#verify-the-download), then [rebuild the tag](#rebuild-the-tag)
and compare your wallet executable and embedded browser extension with the
ones in the published package.

## Offline builds

The [macOS](../.github/workflows/macos-release.yml), [Windows](../.github/workflows/windows-release.yml)
and [Flatpak](../.github/workflows/flatpak-release.yml) workflows check that the
release tag matches the wallet version and points to a commit on `main`.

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

Find the files for your platform on the [Releases page](https://github.com/triamazikamno/railoxide/releases).
Replace `<TAG>` with the release tag, including the leading `v`.

| Platform | Assets |
| --- | --- |
| Flatpak | `RailOxide-<TAG>-x86_64.flatpak`, `RailOxide-<TAG>-no-hardware-x86_64.flatpak`, `RailOxide-<TAG>-aarch64.flatpak`, `RailOxide-<TAG>-no-hardware-aarch64.flatpak`, `RailOxide-<TAG>-build-provenance.tar.gz`, `SHA256SUMS`, `SHA256SUMS.asc` |
| macOS | `RailOxide-<TAG>-macos-arm64.dmg`, `RailOxide-<TAG>-macos-SHA256SUMS`, `RailOxide-<TAG>-macos-SHA256SUMS.asc`, `RailOxide-<TAG>-macos-build-provenance.json` and its `.asc` |
| Windows | `RailOxide-<TAG>-windows-x64.zip`, `RailOxide-<TAG>-windows-SHA256SUMS`, `RailOxide-<TAG>-windows-SHA256SUMS.asc`, `RailOxide-<TAG>-windows-build-provenance.json` and its `.asc` |

Each native checksum file lists one package. The build record has a separate
detached signature from the same key. Flatpak's signed checksums cover all
four bundles and the archive containing their records and source manifests.

## Verify the download

Use a fresh checkout of the exact release tag. Keep downloads outside the
checkout. Obtain the [release public key](https://triamazikamno.github.io/railoxide/flatpak/flatpak-release-public.gpg)
and confirm its fingerprint through a trusted channel. Stop on any failed
signature, digest or record check. An older release without a signed record
does not provide evidence of the original build inputs.

For macOS or Windows, follow the [DMG](install-macos.md#download-the-dmg-manually)
or [ZIP](install-windows.md#download-the-zip-manually) signature and checksum
instructions first. Also download the matching JSON and its `.asc`. In the
download directory, verify the record with the trusted binary keyring.
In Bash, set `tag` to the release tag including `v` and `target` to `macos`
or `windows`, then run the following commands.

```bash
record="RailOxide-$tag-$target-build-provenance.json"
gpgv --keyring "$PWD/flatpak-release-public.gpg" "$record.asc" "$record"
```

For Flatpak, download all the Flatpak assets listed above into a new directory.
Set `tag` to the release tag including `v`.
Use the same trusted key for the archive and the OSTree commit. Set `arch`
to `x86_64` or `aarch64`. Set `variant` to an empty string for hardware or
`-no-hardware` for the restricted variant.

```bash
set -eu
key="$PWD/flatpak-release-public.gpg"
gpgv --keyring "$key" SHA256SUMS.asc SHA256SUMS
sha256sum -c SHA256SUMS
tar xzf "RailOxide-$tag-build-provenance.tar.gz"
package="RailOxide-$tag$variant-$arch.flatpak"
target="flatpak$variant-$arch"
record="RailOxide-$tag-build-provenance/$target.json"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
ostree --repo="$tmp/raw" init --mode=archive-z2
flatpak build-import-bundle --no-update-summary "$tmp/raw" "$package"
ostree --repo="$tmp/verified" init --mode=archive-z2
ostree --repo="$tmp/verified" remote add --gpg-import="$key" release "file://$tmp/raw"
ostree --repo="$tmp/verified" pull-local --untrusted --gpg-verify --remote=release "$tmp/raw" \
  "app/io.github.triamazikamno.RailOxide/$arch/stable$variant"
```

For every platform, set `package` to the downloaded filename and `src` to the
absolute checkout directory. From the download directory, remeasure the
authenticated package with Python 3. Use macOS for DMGs and Linux with
Flatpak and OSTree for bundles. Use `python` on Windows if needed.

```bash
set -eu
commit=$(git -C "$src" rev-parse "refs/tags/$tag^{commit}")
test "$(git -C "$src" rev-parse HEAD)" = "$commit"
python3 "$src/scripts/verify_build_record.py" --tag "$tag" --commit "$commit" \
  --target "$target" "$record" "$package"
```

This checks the tag, source, target and file digest, then compares the
extracted wallet, embedded extension and application inventory with the
record. It assumes you already authenticated the files.

## Rebuild the tag

Use the record's `inputs` and a fresh checkout without compiler caches.
Do not reuse the download as a build input except for the authenticated
Flatpak source manifests. If a required version is unavailable, the
comparison is inconclusive.

- Follow the [macOS](build-wallet-macos.md#build-a-release-dmg-offline) or
  [Windows](build-wallet-windows.md#build-a-release-zip-offline) preparation
  steps for the pinned Rust, Cargo, WASM target and wasm-bindgen. Match the
  [Python distribution](https://www.python.org/downloads/) and check its actual
  compression library with `python3 -c 'import platform,zlib; print(platform.python_implementation(),platform.python_version(),zlib.ZLIB_RUNTIME_VERSION)'`.
- On Apple Silicon select the [Xcode release](https://developer.apple.com/support/xcode/)
  with the recorded build number and SDK using `xcode-select`. This supplies
  Clang, Metal and the linker. Match the recorded deployment target.
- On Windows choose the matching MSVC toolset and SDK under
  [Individual components](https://learn.microsoft.com/en-us/visualstudio/install/modify-visual-studio?view=vs-2022)
  in Visual Studio Installer. Use its x64 Developer PowerShell for the recorded
  compiler and linker. Check that `(Get-FileHash Cargo.lock).Hash.ToLowerInvariant()` matches
  `inputs.lockSha256` in the record. Git can check out files with CRLF or LF
  line endings, which produce different hashes even at the same commit.
- For Flatpak use the builder image pinned by digest in the tagged
  [workflow](../.github/workflows/flatpak-release.yml) and the archive's
  `BUILD-INPUTS`. Match Flatpak Builder and both Freedesktop 25.08 commits
  with `flatpak info --show-commit` for the SDK and Platform. If necessary
  [select a retained commit](https://docs.flatpak.org/en/latest/flatpak-command-reference.html)
  with `flatpak update --commit=HASH REF` in a disposable environment.
  The SDK supplies GCC, Python and zlib. The archived manifests pin Rust,
  its bundled linker, Cargo and wasm-bindgen.

From the checkout after native preparation, run the corresponding offline
package step with recording enabled. Keep the downloaded files separate.

```bash
export RAILOXIDE_BUILD_INPUTS="$PWD/target/build-inputs.json"
python3 scripts/collect_build.py start "$RAILOXIDE_BUILD_INPUTS"
CARGO_NET_OFFLINE=true MACOS_MINIMUM_VERSION=15.0 scripts/package-wallet-macos
python3 scripts/collect_build.py finish "$RAILOXIDE_BUILD_INPUTS" target/macos/release/*.dmg local.json
```

```powershell
$env:RAILOXIDE_BUILD_INPUTS = Join-Path $PWD 'target/build-inputs.json'
python scripts/collect_build.py start $env:RAILOXIDE_BUILD_INPUTS
$env:CARGO_NET_OFFLINE = 'true'
python scripts/windows-packaging.py package
$zip = (Get-Item target/windows/release/*.zip).FullName
python scripts/collect_build.py finish $env:RAILOXIDE_BUILD_INPUTS $zip local.json
```

For Flatpak, set `manifest_dir` to the extracted provenance directory and
`flavor` to `hardware` or `no-hardware`. Use a host of the target architecture
with permission to create an isolated network namespace.

```bash
scripts/build-wallet-flatpak --arch "$arch" --variant "$flavor" --isolate \
  --no-install-deps --cargo-sources "$manifest_dir/cargo-sources.json" \
  --bundle out/rebuild.flatpak --build-record
```

Compare the authenticated record with your new record from the checkout.
Use the absolute path to the authenticated JSON for `published` and replace
`local.json` with `out/rebuild.flatpak.build.json` for Flatpak.

```bash
python3 scripts/compare-builds --scope executable "$published" local.json
```

Success requires compatible inputs and identical bytes in both the delivered
wallet and its embedded ZIP. Review inventory differences separately. Omit
`--scope executable` to require all layers, including the original package,
to match. DMG filesystem metadata and Flatpak bundle timestamps can differ.
A local unsigned Flatpak also lacks the publisher's signed commit.
