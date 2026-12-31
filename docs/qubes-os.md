# Install RailOxide on Qubes OS

Give RailOxide its own Debian qube to keep your wallet separate from other apps. You’ll install Flatpak in the template and RailOxide in the wallet qube.

This guide uses the [build without Ledger or Trezor support](flatpak.md#permissions). If you use DApps, you can [pair Brave in another qube](#pair-a-browser-in-another-qube) later.

## Prepare the Debian template

In **Qube Manager**, clone `debian-13-xfce` and name the copy `railoxide-debian`. Open a terminal in **railoxide-debian** and install Flatpak.

```bash
sudo apt update
sudo apt install flatpak
```

Shut down the template when the installation finishes.

## Create your wallet qube

Create a qube named **railoxide** with the settings below. A disposable qube would erase your wallet on shutdown.

| Setting | Recommended value |
| --- | --- |
| Type | AppVM |
| Template | `railoxide-debian` |
| Net qube | `sys-firewall` |
| Private storage | 16 GiB |

## Install and open RailOxide

Open a terminal in **railoxide** and install the wallet without `sudo`. Accept the prompts for RailOxide and Flathub.

```bash
flatpak install --user https://triamazikamno.github.io/railoxide/flatpak/RailOxide-NoHardware.flatpakref
```

Launch RailOxide from the same terminal. If you prefer to route the whole qube through Tor, [set up Whonix](#use-whonix-for-the-wallet-qube) first.

```bash
flatpak run io.github.triamazikamno.RailOxide
```

With `sys-firewall`, choose **Built-in Tor** so RailOxide can use separate Tor circuits for sensitive requests.

**Back up your recovery phrase and any mnemonic passphrase offline.** Never enter them in dom0.

To launch RailOxide from the Qubes menu next time, open **Qube Settings → Applications** for `railoxide`. Click **Refresh Applications**, move **RailOxide** to the selected list and click **OK**.

## Updates and backups

Use Qubes Update for the template. To update the wallet, close RailOxide and run this in **railoxide**.

```bash
flatpak update --user
```

Shut down `railoxide` and include it in your [encrypted Qubes backup](https://doc.qubes-os.org/en/latest/user/how-to-guides/how-to-back-up-restore-and-migrate.html). Backing up the template alone won’t save your vault.

## Use Whonix for the wallet qube

If you already use [Qubes-Whonix](https://www.whonix.org/wiki/Qubes), you can let `sys-whonix` handle Tor for the whole qube. The steps below switch networks after installation, so the Flatpak download uses your original connection.

1. Shut down `railoxide`. In **Qube Settings**, change **Net qube** to `sys-whonix`, then start `railoxide` again.
2. In a terminal in **railoxide**, check that traffic is going through Tor. Continue only if the result is `True`.

   ```bash
   curl -fsS https://check.torproject.org/api/ip | python3 -c 'import json, sys; print(json.load(sys.stdin)["IsTor"])'
   ```

3. Open RailOxide and choose **Direct**. Whonix [routes traffic through Tor](https://www.whonix.org/wiki/Stream_Isolation#Transparent_Proxy) and you can still use broadcasters. Avoid **Built-in Tor** here to prevent [Tor over Tor](https://www.whonix.org/wiki/Tips_on_Remaining_Anonymous).

> [!WARNING]
> **Direct** uses whichever network the qube is connected to. Switching back to `sys-firewall` can expose your IP address. Disconnect the qube from networking first, switch RailOxide to **Built-in Tor**, then reconnect.

<details>
<summary>Use a SOCKS proxy instead</summary>

Run this in `railoxide`, choose **Proxy** in the wallet and enter the address the command prints. This disables broadcaster discovery.

```bash
printf 'socks5h://%s:9050\n' "$(qubesdb-read /qubes-gateway)"
```

</details>

## Pair a browser in another qube

To connect to DApps, use a separate, persistent qube for Brave. We’ll call it `dapps`. If you use different qube names, change them in the policy and service below.

**Only pair a browser you trust.** The [paired extension](privacy-model.md#browser-extension) can see private balances while the wallet is unlocked and change chain settings. Leave **Allow unlocking** off and enter your vault password only in `railoxide`.

### Prepare the browser qube

In the Debian template for `dapps`, make sure Brave is installed. Install `socat` to forward connections to the wallet.

```bash
sudo apt update
sudo apt install socat
```

Shut down the template and restart `dapps`.

### Connect the two qubes

In **railoxide**, open **Browser pairing** and turn on **Enable browser gateway**. Leave the address at `127.0.0.1:43110`.

In **dom0**, type `sudoedit /etc/qubes/policy.d/30-railoxide.policy` and add the following line. This lets any program in `dapps` reach port `43110` in `railoxide`.

```text
qubes.ConnectTCP +43110 dapps railoxide allow
```

In **dapps**, paste this block into a terminal to forward browser connections to the wallet. The service starts automatically each time you open the qube.

```bash
mkdir -p ~/.config/systemd/user
cat > ~/.config/systemd/user/railoxide-gateway.service <<'UNIT'
[Unit]
Description=Forward the local RailOxide gateway to the wallet qube

[Service]
ExecStart=/usr/bin/socat TCP4-LISTEN:43110,bind=127.0.0.1,reuseaddr,fork "EXEC:qrexec-client-vm railoxide qubes.ConnectTCP+43110"
Restart=on-failure

[Install]
WantedBy=default.target
UNIT
systemctl --user daemon-reload
systemctl --user enable --now railoxide-gateway.service
```

### Install and pair the extension

1. In RailOxide, choose **Install extension…**. Open the address it shows in Brave in `dapps`.
2. [Download and verify the extension](browser-extension.md#install-from-the-desktop-app) using the checksum from the wallet window. Follow the instructions on the page to load it in Brave.
3. In RailOxide, click **+** next to **Paired browsers**. Enter the six-digit code in the extension. You can now [connect to a DApp](browser-extension.md#connect-a-dapp).

### Troubleshooting

<details>
<summary>The install page won’t open</summary>

Check that RailOxide is running and the browser gateway is on. In `dapps`, run `systemctl --user status railoxide-gateway.service`. The wallet, service and dom0 policy must all use the same port.

</details>

<details>
<summary>The extension gets stuck loading</summary>

1. Open `brave://settings/system`, enable **Use graphics acceleration when available** and relaunch Brave.
2. Open `brave://gpu` and check **GL_RENDERER**. Only use the workaround below if it lists **llvmpipe**.
3. Quit Brave completely. In **dapps**, run the following command. It overrides the GPU blocklist for all tabs in this session.

   ```bash
   LP_NUM_THREADS=0 MESA_SHADER_CACHE_DISABLE=true brave-browser --disable-gpu-compositing --ignore-gpu-blocklist
   ```

4. Go back to `brave://gpu`. Under **Driver Information**, check that **Sandboxed** says **true** before opening the extension. If it says **false**, quit Brave.

</details>

### Disconnect a browser

Choose **Revoke pairing** in RailOxide. If no other browsers use the gateway, turn it off.

To remove the connection between qubes, run `systemctl --user disable --now railoxide-gateway.service` in `dapps`. Delete the policy file you created in dom0 and shut down `dapps` to close any remaining connections.
