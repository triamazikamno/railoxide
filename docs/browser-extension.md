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

1. Use desktop Brave based on Chromium 130 or later. In `brave://extensions`, enable Developer mode and select **Load unpacked**.
2. Select the absolute `target/browser-extension` directory printed by the build script.
3. Pin **RailOxide Gateway** extension and open its action popup.

For updates, rebuild and click **Reload** on the extension card.

## Pair and connect

Open **Browser pairing** in the desktop sidebar, above the network status pill. Turn on **Enable browser gateway** and choose the **+** action at the right of **Paired browsers**, with the tooltip **Create new pairing**. Enter the displayed 6-digit code in the browser extension.

## Connect a DApp

1. Open the DApp in its own tab. In the extension, select the amber crossed-out eye next to **Settings** to open **Sites**.
2. Check the address, then choose **Make RailOxide visible** → **Allow discovery**. This lets the DApp find the wallet without granting new account access. If the wallet doesn’t appear, reload the tab.
3. Choose RailOxide in the DApp or select **Connect account to DApp** in **Sites**. Review the address, account and network before choosing **Connect**.

If you see a phishing warning, reject the request unless you know the listing is wrong.

**Brave Tor windows** require **Allow in Private** under `brave://extensions` → **RailOxide Gateway** → **Details**. Reload the Tor tab after allowing discovery. Sites you save in private windows stay in your regular browser profile.

For older DApps, **Settings** offers **Use window.ethereum** and **Appear as MetaMask**. Both are off by default. Another wallet can prevent RailOxide from taking over `window.ethereum`. Reload the DApp after changing either setting.

## Manage site access

Select the eye or globe next to **Settings** to open **Sites**. Use the site’s **⋯** menu to manage what it can see.

- **Hide RailOxide** keeps the account approval. Reload or close open tabs to finish hiding the wallet. Making it visible again can reconnect the account immediately.
- **Disconnect from DApp** revokes account access without changing visibility.
- **Disconnect and hide…** revokes account access and hides the wallet.

**Settings** → **Make RailOxide visible to all sites** lets every site detect the wallet. When you turn it off, only individually saved sites keep access. See the [privacy model](privacy-model.md#browser-extension).

## Browser permissions

RailOxide uses `tabs` to identify the current site and `scripting` to make the wallet available there. It needs browser access to the sites you choose and to the desktop gateway.

If your browser blocks access, open **Sites** and choose **Restore site access** for saved sites or **Retry** for the gateway. If you see **Endpoint rejected**, check the gateway address and choose **Reconnect**.
