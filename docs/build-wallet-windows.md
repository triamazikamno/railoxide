This guide builds the RailOxide desktop wallet binary from source on Windows with Ledger and Trezor support enabled.

The commands below target Windows 11.

## Install System Dependencies

Run the dependency installation commands from PowerShell. Visual Studio Build Tools may request administrator elevation.

```powershell
winget install --id Git.Git --exact --source winget --silent --accept-source-agreements --accept-package-agreements --disable-interactivity
winget install --id Rustlang.Rustup --exact --source winget --silent --accept-source-agreements --accept-package-agreements --disable-interactivity
winget install --id Kitware.CMake --exact --source winget --silent --accept-source-agreements --accept-package-agreements --disable-interactivity
winget install --id LLVM.LLVM --exact --source winget --silent --accept-source-agreements --accept-package-agreements --disable-interactivity
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --source winget --silent --accept-source-agreements --accept-package-agreements --disable-interactivity --override "--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --add Microsoft.VisualStudio.Component.VC.Tools.ARM64 --add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 --add Microsoft.VisualStudio.Component.Windows11SDK.26100 --add Microsoft.VisualStudio.Component.VC.CMake.Project --add Microsoft.VisualStudio.Component.VC.Redist.14.Latest"
```

Refresh the current PowerShell session's `PATH` after installing tools:

```powershell
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User") + ";C:\Program Files\LLVM\bin"
git --version
rustup --version
cmake --version
clang --version
```

## Install Rust 1.100.1

Install the toolchain required by the workspace and add the Windows x64 target:

```powershell
rustup toolchain install 1.100.1
rustup target add x86_64-pc-windows-msvc --toolchain 1.100.1
```

## Clone The Repository

```powershell
git clone https://github.com/triamazikamno/railoxide.git
cd railoxide
```

## Build With Hardware Wallet Support

Run Cargo inside the Visual Studio developer environment. SQLite is compiled from the locked `libsqlite3-sys` crate, so no separate SQLite download is needed:

```powershell
$HostArch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User") + ";C:\Program Files\LLVM\bin"

cmd.exe /c "`"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\VsDevCmd.bat`" -arch=x64 -host_arch=$HostArch && cargo +1.100.1 check -p wallet --features hardware --target x86_64-pc-windows-msvc"
cmd.exe /c "`"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\VsDevCmd.bat`" -arch=x64 -host_arch=$HostArch && cargo +1.100.1 build --release -p wallet --features hardware --target x86_64-pc-windows-msvc"
```

The wallet binary is written to:

```powershell
target\x86_64-pc-windows-msvc\release\wallet.exe
```

Copy `wallet.exe` into its own directory before running or distributing it:

```powershell
New-Item -ItemType Directory -Path "target\windows\RailOxide-x86_64-windows" -Force
Copy-Item -LiteralPath "target\x86_64-pc-windows-msvc\release\wallet.exe" -Destination "target\windows\RailOxide-x86_64-windows\wallet.exe" -Force
```

Verify the binary starts far enough to parse command-line options:

```powershell
.\target\windows\RailOxide-x86_64-windows\wallet.exe --help
```

Run the wallet:

```powershell
.\target\windows\RailOxide-x86_64-windows\wallet.exe
```

To store wallet data in a custom location:

```powershell
.\target\windows\RailOxide-x86_64-windows\wallet.exe --db-path "$env:LOCALAPPDATA\RailOxide"
```

Create a redistributable ZIP:

```powershell
Compress-Archive -LiteralPath "target\windows\RailOxide-x86_64-windows" -DestinationPath "target\windows\RailOxide-x86_64-windows.zip" -Force
```

## Build a release ZIP offline

Use a fresh checkout, Python 3 and a new x64 Visual Studio Developer PowerShell
session on an x64 host. While online, install the workspace toolchain and
checksum-verified wasm-bindgen, then prepare an empty Cargo home for native,
host and WASM dependencies.

```powershell
$match = Select-String -LiteralPath Cargo.toml -Pattern '^rust-version = "([0-9]+\.[0-9]+\.[0-9]+)"$'
$env:CARGO_TOOLCHAIN = $match.Matches[0].Groups[1].Value
rustup toolchain install $env:CARGO_TOOLCHAIN --profile minimal --target wasm32-unknown-unknown
python scripts/install-browser-extension-tools.py target/browser-extension-tools
$env:Path = "$PWD\target\browser-extension-tools\bin;$env:Path"
$env:CARGO_HOME = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
python dev/release/prepare.py x86_64-pc-windows-msvc
```

After the offline metadata checks pass, disconnect and run the package
command in the same session. It builds the extension and the wallet with a
static C runtime, then writes the ZIP and checksum to `target\windows\release`.

```powershell
$env:CARGO_NET_OFFLINE = 'true'
python scripts/windows-packaging.py package
```

The offline setting applies to Cargo for this session. [Release CI](releasing.md#offline-builds)
also runs the package command under a temporary standard account with an outbound firewall rule.

For a [release comparison](releasing.md#rebuild-the-tag), leave `RUSTFLAGS`
and `CARGO_ENCODED_RUSTFLAGS` unset. Match the MSVC toolset and Windows SDK
versions in the signed record. Compare the extracted `wallet.exe` and the
complete ZIP separately.

Each ZIP entry uses the Git commit time in UTC, rounded down to ZIP's two-second
precision. CI passes that time through `SOURCE_DATE_EPOCH`. Local packaging
reads the timestamp from `HEAD` when the variable is unset.

## Hardware Wallet USB Access

The `hardware` feature enables Ledger and Trezor integration through `coins-ledger`, `hidapi-rusb`, and `trezor-client`.

Windows does not need Linux udev rules. If the app builds but cannot open a connected hardware wallet, update the device firmware, close Ledger Live or Trezor Suite if it has exclusive access, reconnect the device, and confirm Windows can see it in Device Manager.

Current hardware-wallet support is hardware-derived software custody. The device is used to derive profile material, while RAILGUN transaction preparation and signing still happen in desktop memory.

## Troubleshooting

If `cargo`, `cmake`, or `clang` is not found after installing tools, refresh `PATH` in the current shell:

```powershell
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User") + ";C:\Program Files\LLVM\bin"
```

If a build script reports `VCINSTALLDIR = None`, `link.exe` is missing, or MSVC libraries are missing, run Cargo through `VsDevCmd.bat` as shown above instead of from a plain shell.

If `ring` fails with `failed to find tool "clang"`, install `LLVM.LLVM` with `winget` and refresh `PATH`.

If `aarch64-pc-windows-msvc` fails in `corosensei`, build `--target x86_64-pc-windows-msvc` as shown above. Windows on ARM can run the resulting x64 binary through Windows emulation.

If the GUI fails to open even though `wallet.exe --help` works, update the GPU driver and confirm Vulkan-capable graphics are available.
