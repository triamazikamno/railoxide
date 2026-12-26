## Install from the desktop app

A desktop build serves the extension only if `target/browser-extension.zip`, or the file named by
`RAILOXIDE_EXTENSION_BUNDLE`, existed when that build was made. The source installers, macOS
packager, Flatpak builds, and Nix package build and embed the extension automatically.
For a manual Cargo build, run `scripts/build-browser-extension` first and set
`RAILOXIDE_EXTENSION_BUNDLE` to the absolute ZIP path when building the wallet.

1. Open **Browser pairing** in the desktop sidebar and turn on **Enable browser gateway**.
2. Choose **Install extension…** under **Paired browsers**.
3. Open the address the dialog shows in the browser you want to pair, on this machine or on another one that can reach the listener.
4. Download the zip from the page.
5. Before extracting it, run the check command for that machine's system from the desktop install dialog, in the folder that holds the file. The command carries the expected SHA-256 and prints `OK` (Linux, macOS) or `True` (Windows PowerShell) when the file matches; otherwise delete the file. The page and the zip travel over plain HTTP, so anyone who can replace the zip can also rewrite the page and what its copy buttons copy. Take the hash and the command only from the desktop app.
6. Follow the page to extract the zip and load the folder through the browser's extension page.

## Build and load

Use the native development prerequisites, Python 3, the `stable` Rust toolchain at version 1.100.1 or later with the `wasm32-unknown-unknown` target, and exactly `wasm-bindgen-cli 0.2.127`.
Install missing tools with:

```sh
rustup toolchain install stable --profile minimal --component rustfmt --component clippy --target wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.127 --locked
scripts/build-browser-extension
```

The build script also writes `target/browser-extension.zip`, which the desktop build embeds when it exists and serves from the install page. A desktop build made before the archive existed does not notice it appearing; run `touch bins/wallet/build.rs` (or set `RAILOXIDE_EXTENSION_BUNDLE` to the archive path) before rebuilding. After changing the version in `extensions/railoxide/manifest.json`, run `scripts/build-browser-extension` again before building the desktop, otherwise the desktop reports the new version while serving the previous archive.

ZIP entries use `SOURCE_DATE_EPOCH` when set, otherwise the checkout's Git commit time.
Times are stored in UTC at ZIP's two-second precision. Source exports without either
timestamp and dates before 1980 use 1 January 1980, the earliest ZIP date.

1. Use desktop Brave based on Chromium 120 or later. In `brave://extensions`, enable Developer mode and select **Load unpacked**.
2. Select the absolute `target/browser-extension` directory printed by the build script.
3. Pin **RailOxide Gateway** extension and open its action popup.

For updates, rebuild, use **Load unpacked** again, extension will reload automatically.

## Pair and connect

Open **Browser pairing** in the desktop sidebar, above the network status pill. Turn on **Enable browser gateway** and choose the **+** action at the right of **Paired browsers**, with the tooltip **Create new pairing**. Enter the displayed 6-digit code in the browser extension.

## Connect a dapp

Choose RailOxide in the dapp's wallet selector. EIP-6963 discovery coexists with Brave Wallet by default and leaves Brave's global wallet setting under your control.

For older dapps, **Use window.ethereum** and **Appear as MetaMask** are separate opt-ins, both off by default. They live with the toolbar mode behind the settings (gear) menu in the popup header. The first attempts to install RailOxide as `window.ethereum`; another wallet can prevent replacement. The second advertises MetaMask compatibility. Reload dapp pages after changing either preference.

When a phishing list held by the desktop app names the site, the connection request shows a warning right below the site, for example `This site is on the MetaMask phishing list. Reject the request unless you know the listing is wrong.` The desktop app checks the site and sends the extension only the names of the lists that name it; the extension never holds a list. **Connect** stays enabled. An extension built before the warning was added shows the request without it.
