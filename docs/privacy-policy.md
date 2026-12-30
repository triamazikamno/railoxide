# RailOxide Privacy Policy

Last updated December 29, 2026

This policy covers the [RailOxide desktop wallet](https://github.com/triamazikamno/railoxide) and its companion browser extension, RailOxide Gateway. Neither requires registration or sends usage analytics or crash reports. The wallet does not send your recovery phrase to the developers. They cannot restore your wallet for you.

## What stays on your device

RailOxide encrypts wallet secrets, private transaction history and private balance data in your local profile. Settings, some sync metadata and public caches sit outside the encrypted vault. Settings can include credentials in RPC or proxy URLs. Diagnostic logs can include public addresses in errors returned by network providers. Some warnings also reach your operating system's logs.

## What leaves your device

By default, the desktop wallet routes HTTP and RPC requests through built-in Tor. A service can still see what you ask for and when. If you choose Proxy mode, your proxy operator can see your IP address and connection destinations. Direct mode and individual endpoints marked Direct can expose your IP address to the services you contact.

- Blockchain providers (RPCs) can see the public addresses and tokens you check, along with transaction details you send for simulation, fee estimation or submission.
- IPFS gateways can see which chain snapshots and proving files you request. The indexers that publish the snapshots don’t receive these download requests.
- RailOxide does not operate the default Squid endpoints for quick sync. When the wallet uses Squid, the operator of the selected endpoint can see which block ranges it requests.
- By default, RailOxide checks proof of innocence (POI) status locally using downloaded data. Choosing a POI proxy sends it blinded identifiers for individual private notes.
- Broadcasters and block builder relays receive transactions you ask them to submit. Broadcasters and Waku network peers can recognize RailOxide traffic.
- Swap and bridge providers such as CoW Protocol, Across and 1Click can receive amounts, tokens, chains and sender or recipient addresses when you request quotes or place orders.
- Connected apps receive the public accounts you share with them. WalletConnect encrypts messages between the wallet and the app. Its relay can associate sessions through a persistent identifier for each Private wallet and see message timing.
- GitHub receives requests when you check for updates. Your browser and package manager may also contact download services independently of the wallet's network settings.

Each service controls its own logs and retention. See the [privacy model](privacy-model.md) for details and ways to limit what you share.

## Browser pairing

The paired extension can display balances and change network settings. If you enable **Allow unlocking**, it can also send your password and mnemonic passphrase to the desktop wallet. The browser and desktop app both store the pairing credential unencrypted. Pair only browsers you trust.

RailOxide is hidden by default. You can allow individual sites or all sites to find it. Those sites and their scripts can observe the desktop wallet’s connection and lock status even without account access. Trackers can use these changes to link visits across sites.

The extension saves site choices in your regular browser profile, including choices made in private windows. The desktop wallet checks sites against downloaded phishing lists locally. Hiding the wallet keeps existing account approvals. You can revoke approvals and pairings in the desktop app.

## What you can remove

Clearing Activity history leaves the notes and other records the wallet needs to recover your balances. Your profile can remain after you uninstall RailOxide. Verify your recovery backups before removing it. See the [Linux](flatpak.md), [macOS](install-macos.md) and [Windows](install-windows.md) guides for profile locations. Browser data, system logs and backups may retain separate copies.

Deleting local data cannot erase blockchain records. Shield deposits and unshield withdrawals expose public addresses, tokens and amounts. Observers may link them by amount and timing.

## Questions

For general questions, contact the maintainers through [GitHub Issues](https://github.com/triamazikamno/railoxide/issues). Issues are public. Never post recovery phrases, keys, passwords, wallet addresses or unreviewed logs.
