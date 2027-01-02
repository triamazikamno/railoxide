# RailOxide Privacy Model

RailOxide is privacy-oriented, but metadata privacy still depends on the network mode, POI source, and infrastructure choices you make.

The recommended default posture is built-in Tor with indexed POI artifacts.

## Recommended Defaults

By default, RailOxide uses:

- Built-in Tor for wallet HTTP/RPC traffic.
- Indexed POI artifacts for normal POI reads.
- Official POI artifact publisher and gateway settings.

This default avoids sending wallet blinded commitments to the POI proxy for normal POI status and proof reads. The wallet downloads signed POI artifact snapshots, keeps a local POI cache, and uses that local cache when checking received UTXOs or preparing spends.

## Network Modes

RailOxide has three network modes.

| Mode | Privacy posture | Notes |
| --- | --- | --- |
| Built-in Tor | Recommended default | Routes wallet HTTP/RPC traffic through the bundled Tor client. A system Tor daemon is not required. |
| Proxy | User-controlled | Routes wallet HTTP/RPC traffic through the configured proxy. Embedded Waku libp2p transports are disabled in proxy mode to avoid proxy bypass. |
| Direct | Privacy-degraded | Sends outbound requests over the normal network. Use only when you intentionally accept that remote services can see your network address. |

Direct mode is explicit because it exposes more metadata to services the wallet contacts.

## POI Sources

RailOxide supports two POI read sources.

| POI source | Recommended | What it exposes |
| --- | --- | --- |
| Indexed artifacts | Yes | Downloads signed public POI snapshots and uses local cache reads for normal wallet POI checks. The POI RPC URL is still used to live-tail recent public POI events. |
| POI proxy | No, unless you trust the operator | Sends blinded commitment hashes associated with UTXOs you are receiving or preparing to spend to the POI RPC operator. |

Use indexed artifacts unless you have a specific reason to trust and use a POI proxy directly.

## What Remote Services Can Observe

RailOxide reduces unnecessary leaks, but remote services can still observe metadata for the requests they receive.

Services that may observe request metadata include:

- RPC providers, including providers queried for public balances, gas quotes, public-account actions, and on-chain token price-oracle reads.
- POI services.
- Artifact gateways.
- Public broadcasters.
- Waku peers.
- The WalletConnect relay. It sees a relay ID that stays the same for each Private wallet, which dapp sessions use that ID, and when messages are sent. It can't read the messages, which are encrypted between the wallet and the dapp.
- Swap and bridge services such as CoW Protocol, Across and 1Click see the quotes and orders you request through them. These requests can include tokens, amounts, chains and sender or recipient addresses. Private swaps use new stealth accounts unless you choose to reuse one, which links the swap to that account's earlier activity.
- Squid indexers, on chains that use one for quick sync.
- GitHub, when you check for updates.

Token metadata is built in or user-configured. Price anchors for evaluating transaction fees are read from on-chain oracles through configured RPC providers, not through a separate token telemetry service.

When RailOxide refreshes a Public account's balances, it queries every token set up for that chain. In built-in Tor mode, each account is read over its own circuit, except on endpoints set to Direct. Accounts are read in random order with short random pauses, which makes linking them by timing harder but not impossible. If a balance read goes to an endpoint set to Direct, that provider sees your IP address and can link it to the accounts it reads. The built-in token list is the same in every RailOxide wallet. Whether you added a custom token in Settings or approved a dapp's request to watch it, the same token list applies across wallets in the profile. An RPC provider that sees that token queried for several accounts on the chain can use it to link them. A dapp can propose a token no one else uses for this purpose, but it learns nothing unless it works with the RPC provider.

When you unshield to one of your own Public accounts, the wallet adds the amount to that account's balance instead of reading it, and marks the balance as predicted. Refresh, Fetch balances and Auto then skip the account, and opening the browser extension doesn't read it. The next read comes when you act on the account, such as refreshing it or opening Send or Shield for it in the desktop app. If the account also paid the gas for the unshield, the wallet reads it right away. If you switch networks before the result arrives, the wallet predicts nothing, and a later refresh reads the account. Predictions aren't saved, so after a restart or a wallet switch Refresh and Auto include the account again. Refreshing the account or spending from it soon after the unshield still shows the RPC provider its address at that time. If you connect your own node, public RPCs don't get these balance reads.

Self-broadcast and public-account actions may preflight or submit against multiple configured RPC providers for reliability. Each selected provider can observe the public transaction metadata it receives.

Artifact gateways can observe artifact downloads, including timing and requested artifact paths. With the recommended Tor or proxy modes, those requests are routed through the selected network path. In direct mode, gateways can also observe your network address.

## Connecting Your Own Node

A public RPC sees which Public addresses you check on a chain, and when. If you unshield to an address and check its balance soon after, the timing can link that address to your private transaction. For one of your own Public accounts the wallet usually shows a predicted balance instead of reading it, but refreshing or spending from that account soon after has the same effect. Checking several addresses can also link your Public addresses to each other. Tor hides your IP address but not this timing.

If you run a node, select **Connect your own node** in first-start setup or in a chain's settings. It works for each chain separately and does this:

- It adds a row for your node, which then gets the chain's balance reads, account reads and private sync reads.
- It stops those reads on every endpoint not marked Direct. Endpoints already marked Direct keep their settings, so turn General and Sensitive off for them if you don't want them to get reads.
- It leaves the Submit settings alone. The public RPCs still get the transactions you send, and a chain ID check before the wallet uses them. Leave Submit off for your node. A node announces transactions from its own IP address, which can be linked to you.

If your node is offline, the wallet doesn't fall back to the public RPCs. Balances and sends on that chain can stop until the node is back.

The wallet connects directly to an address on your computer or home network, because Tor can't reach it. It reaches any other address through Tor or your proxy, unless you mark the endpoint Direct. In Direct network mode, the wallet follows your system's proxy settings, even for a node on your computer, so a proxy set there can see those reads. It asks for confirmation before it first uses a Direct endpoint on another computer, but not for one on the same computer.

A hosted RPC is not your own node, even if only you have its URL. Its operator would see all your Public addresses on the chain. The wallet can't tell the two apart, and it can't tell where a tunnel on your computer leads.

Use an https address for a node on another computer if you can. Over http, others on the way can read and change the traffic. That can be a Tor exit, the proxy or, on a home network, another device. With https the traffic is encrypted and the wallet checks the node's certificate.

A node that keeps no old history, such as one without logs from before Ethereum's merge, needs quick sync, indexed artifacts or an archive endpoint for the first private sync. Without any of them, that sync stops at the first blocks the node can't serve. An archive endpoint gets block hashes and Railgun contract logs, but no account addresses.

## Chain Data Sources

The wallet trusts its RPC providers, indexers and artifact sources for the commitment and nullifier data it syncs, and does not cross-check them against each other or against the contract. A dishonest source can hide incoming funds or show notes that don't exist, so balances can be wrong. It can't spend or redirect your private funds this way, because the Railgun contract rejects proofs built on unknown data. The wallet simulates a send before submitting it, which catches bad data unless the same provider also fakes the simulation. A self-broadcast send can then be mined and fail, and your public account still pays its gas.

## Public Broadcasters

Public broadcasters help submit private transactions without using your own public account for every transaction. A broadcaster can still observe metadata required to evaluate and relay the request it receives. Broadcasters and Waku peers can tell that a request comes from RailOxide rather than another Railgun wallet. On Arbitrum, private transactions RailOxide sends through a public broadcaster can also be told apart on chain, because they bind a minimum gas price of zero.

A private send or unshield that takes several transactions goes to the broadcaster as one batch. A broadcaster can submit only part of it, for example just the transaction that pays its fee, and still report the batch as submitted. Unshields that pay out the native token or add a gas top-up are bound into one execution and can't be split. The send review warns when a batch can be split, unless a remembered spend approval skips the review. Before sending again after such a send, check what arrived, since part of the batch may already have gone through.

A broadcaster can also report a send as submitted without sending it, and send it later. When you pay the same recipient in the same token while an earlier send or unshield isn't confirmed, the review warns that the recipient could be paid twice. A remembered spend approval doesn't skip that review. There is no warning after a broadcaster refuses a send, or after you clear the earlier one from Activity.

RailOxide also monitors public broadcaster availability through Waku. In proxy mode, embedded Waku libp2p transports are disabled to prevent proxy bypass.

## Block Builder Sponsorship

With block builder sponsorship, a block builder sends ETH for gas to the Public account that signs your self-broadcast, and the private transaction pays the builder back from your private WETH. Every sponsored bundle relay set for the chain receives the signed transaction, and the chain shows which account signed it.

You trust the builder to send that ETH. Nobody can change the recipient or amounts you approved, but nothing on chain makes the payment to the builder depend on the ETH arriving. You can pay for ETH you didn't get in two ways:

- A dishonest builder can take the private part of the transaction and send it from its own account. Your send or unshield still goes through, but the builder keeps the unused gas money that the fee card lists as "Excess deposited to signer".
- If the signing account holds more ETH than the wallet last read, the builder may send less ETH than you pay for, or none. The account then pays gas from its own balance, and the builder still gets the full payment. An honest builder can do this too, so refresh the account's balance before you send.

Either way, the loss can't exceed the sponsorship payment you approved.

## Amount Privacy Hints

The Shield and Unshield forms show how many past deposits and exits used the same amount, how many deposits of the token sit in the relevant commitment tree, and a list of good and bad privacy factors.

Shield explains that the token, amount and timing can link a public deposit to a later withdrawal. When an Unshield spends a note from a deposit less than 24 hours old, the wallet shows the deposit's age and explains the timing risk. Both explanations work without amount statistics.

The counts come from an amount-statistics snapshot that the indexed artifact source publishes for each chain. The wallet resolves the source's amount-statistics IPNS name and downloads the whole snapshot through the artifact gateways when a chain session starts and then once an hour. Every wallet syncing a chain from the same source downloads the same snapshot. No request depends on the selected token, an entered amount, your balances or history, or which form is open, and nothing is fetched before first-start setup finishes. The requests use the active network mode, like other artifact downloads.

The wallet checks the publisher's signature on the manifest that names the snapshot, the chain, and the snapshot's hash and size before using it, and keeps it in the public cache outside the encrypted vault. The stored snapshot holds no wallet data. A custom indexed artifact source without an amount-statistics IPNS name, or disabled indexed artifacts, means nothing is fetched. The forms then show only the factors that need no statistics: who sends the transaction, whether the recipient deposited before, how old the spent deposit is, and the network mode.

Matching against your amount, notes and history happens on your device. The hints never block an action or add a confirmation, and they never call an amount or transaction safe. They describe past public activity as the indexer reports it:

- Counts lag the chain by the indexer's confirmation depth and publish interval, plus up to an hour between wallet refreshes. A snapshot whose block is more than six hours old is shown as out of date and its counts are hidden.
- Each shield counts once. The statistics do not count distinct depositors.
- The number of deposits large enough to fund an exit is a lower bound.
- A good factor does not make a transaction unlinkable. Observers can also use timing, the gas payer, recipient history and other signals the hints do not cover.

## Phishing Site Lists

When a site in the paired browser or a WalletConnect dapp asks to connect, sign or send, the review warns if the site is on a phishing list the wallet holds, for example "This site is on the MetaMask phishing list." The warning never blocks an action or adds a confirmation. Today the only list is MetaMask's `eth-phishing-detect`.

The indexed artifact source publishes the lists as signed snapshots. The wallet resolves the source's site-lists IPNS name and downloads each list as a whole snapshot through the artifact gateways when a wallet unlocks, then once an hour until it locks. A snapshot it already holds is not downloaded again. Every wallet using the same source fetches the same bytes. No request depends on the sites you visit, the dapps you connect or which dialog is open. The requests use the active network mode, like other artifact downloads. A custom indexed artifact source without a site-lists IPNS name, or disabled indexed artifacts, means nothing is fetched and sites aren't checked against any list.

Wallets that read site lists resolve one more IPNS name than older versions, so an artifact gateway can tell which range of versions a wallet belongs to. Other artifact requests already reveal about as much.

The wallet checks the publisher's signature on the manifest that names the snapshots, and each snapshot's hash and size, before using them. It keeps them in the public cache outside the encrypted vault. The stored lists hold no wallet data, and Reset public sync caches clears them.

Matching happens on your device, and the site's host is not sent anywhere to check it. The check has limits:

- Only entries that name a host are applied. An entry that names a single page on a shared host, such as a page under `sites.google.com`, is not.
- A site in the paired browser is checked by the origin the browser reports. A WalletConnect dapp declares its own URL, so a phishing dapp can give a real site's address and pass the check. The warning still appears when a dapp declares a listed host.
- The wallet shows nothing for a site no list covers. That doesn't make the site safe. Lists miss new phishing sites, and the wallet uses only the lists its source publishes.

## Dapp Transaction and Signature Descriptions

When you review a transaction from WalletConnect or the paired browser, RailOxide uses its built-in interpretations first. For other contract calls, it looks for a community description in a snapshot of Ethereum’s ERC-7730 registry compiled into the wallet. The [bundled revision](../crates/erc7730/generated/SOURCES.md) covers all 2,160 indexed deployments across 152 chains and all 3,301 call formats, including inherited formats. New contracts and changes after that revision may be missing.

For typed signatures (EIP-712) from either source, the wallet checks for a token permit first. For other messages it uses the same registry snapshot and a [wallet-maintained CoW order description](../crates/erc7730/local/eip712-CoW.json) for Ethereum, BNB Chain, Polygon, Arbitrum One and Base. The signed chain, verifying contract, domain constraints and message types must match. The registry lists Safe implementations, so an ordinary Safe signing with an unlisted proxy address gets a generic review. The wallet never looks up the proxy's implementation.

Lookup and formatting happen on your device, even before sync or with indexed artifacts turned off. The wallet uses local settings and address book entries and ignores descriptions, labels and descriptor URLs supplied by the dapp. It makes no network requests to look up descriptions, contract code, token details, names, prices or order app data, even when it finds no match.

Signing can authorize token transfers. Both community and wallet-maintained descriptions can be wrong or incomplete. Check the signed terms in the raw request. Calls shown inside a message are inferred from those terms. Reviewing the signature does not simulate or submit those calls.

The usual network activity for fees and submission still applies. Choosing **Simulate on network** sends transaction details to the configured RPC provider. If you approve a generic contract call, the wallet estimates gas before signing, even if you skipped simulation.

Community descriptions can be wrong or omit operations, even when every displayed call decodes. A contract can change what it does without changing its address. Check the actual target, attached native value and raw request. A match does not verify the contract or guarantee what will happen.

The chain, contract, function selector and full call data must match. If the contract is unlisted, the data has extra bytes or the call exceeds decoding limits, you can still review the undecoded call and inspect the raw data.

In a batch, **Partially decoded transaction** means some details are unknown. You can still inspect the recognized operations and the raw data for unknown calls. The wallet infers nested calls and their risks from the community description. If it cannot reliably separate the calls, it leaves the enclosing call undecoded.

## Browser Extension

A paired browser extension is wallet UI. It can show the selected accounts and their balances and edit chain settings, including RPC endpoints that bypass Tor. If you turn on Allow unlocking for the pairing, which is off by default, it can also unlock the wallet with the vault password and any mnemonic passphrase typed into it. Its own confirmations, such as the one for bypassing Tor, run in the browser. Settings saved from the extension stay after you remove the pairing. The pairing credential is stored unencrypted in the browser profile and in the desktop app's settings, so a program running under your OS account can copy it and act as the paired browser, including reading private balances while the wallet is unlocked. Pair only browsers you control, and if you remove a pairing because you stopped trusting that browser, review Settings > Chains.

RailOxide is hidden by default. You can make it visible to individual sites (scheme, host and port) or to all sites. Even without account access, those sites and their scripts can tell when the desktop wallet connects, disconnects, locks or unlocks. While it’s unlocked, they can also ask for the current network. A tracker on several sites can match the timing of these changes to link your visits.

The extension reads the active tab’s address and saves your visibility choices in your browser profile. Sites saved in private windows, including Brave Tor windows, stay in your regular profile after you close them.

Turning off all-sites visibility releases broad browser access and requests access for saved sites and the desktop gateway. Your browser may grant this automatically. Gateway access alone doesn’t make the wallet visible to that site.

Hiding RailOxide stops wallet updates, but open tabs can still detect it until you reload or close them. A previously approved account can reconnect as soon as the wallet is visible again. To revoke approval, choose **Disconnect from DApp** in [Sites](browser-extension.md#manage-site-access).

## Viewing Access and Proof Maintenance

A shareable viewing key reveals past and future private activity to anyone who holds a copy. Access cannot be revoked by deleting a wallet, changing a vault password or moving funds. Keep the key and all backups protected. The key cannot authorize spending or replace your recovery phrase or signing device. A paired browser with Private access can still see the unlocked wallet's activity. It receives no viewing key.

Each import has its own encrypted cache and maintenance setting, even when two wallets share a receive address. With maintenance off, RailOxide still downloads chain data and checks POI status using your configured [POI source](#poi-sources). A proxy can observe wallet-related queries. The wallet retains encrypted evidence for possible later recovery. Unchecked history does not mean a proof failed.

Turning on **Maintain proofs of innocence** permits proof-specific requests, circuit downloads, generation and publication for eligible past and future transactions. This may reveal timing and wallet-related activity to services handling those requests. Proof recovery depends on the available evidence and your configured sources. Other installations keep their own settings, so we recommend enabling maintenance on just one.

## Wallet Storage

The encrypted wallet vault protects wallet secrets and decrypted-wallet cache material. Wallet UTXO payloads, pending-output POI contexts, and output POI recovery records are encrypted with wallet view capability before they enter the local database. Their workflow-row keys are opaque, domain-separated HMAC identifiers rather than transaction hashes, commitments, NPKs, or output roles. Authentication binds each encrypted payload to its record kind, wallet-chain namespace, and opaque row ID.

Lower-sensitivity coordination metadata remains plaintext by product decision. This includes the wallet-chain ownership index, `wallet_meta` checkpoint and safe-head fields, and wallet sync actor/reset state. These records can reveal local wallet organization and synchronization progress, but not the encrypted transaction-correlatable POI workflow payloads.

Released plaintext pending-output and recovery rows migrate after the matching view capability is unlocked and before the wallet actor starts. Hardware-derived wallets therefore require the matching hardware view capability. Migration is retryable and fail-closed: runtime reads do not mix old plaintext rows with encrypted rows, and malformed or conflicting rows stop startup for that wallet-chain namespace.

Logical migration removes plaintext rows from current database tables and atomically schedules database compaction. RailOxide does not swap or compact a live shared database handle; compaction runs before handles are exposed on the next cold database open. Until that restart completes, freed pages and pre-migration backups may still contain old plaintext bytes.

If you skip building the prover cache, the wallet downloads each circuit the first time a private transaction or proof needs it. The cache then shows anyone with access to the profile, even while it is locked, which transaction shapes you first used and when, and the artifact gateway sees which circuit you fetch moments before the transaction is submitted. Building the cache during setup or while locked downloads the included circuits ahead of time. Their compiled files can still reveal when you first used each circuit. To precompile them too, build the cache in Settings after unlocking and before your first proof.

App settings are stored outside the encrypted vault and may include:

- Proxy URLs.
- RPC endpoints.
- POI RPC URLs.
- Waku endpoints.
- Custom infrastructure settings.

Avoid putting credentials or API tokens in URLs when possible.

## Logs

RailOxide UI logs are intended for non-sensitive diagnostics. Errors returned by RPC nodes are logged as received and can include your Public account addresses. When the wallet is started from the desktop, warnings also go to the system journal. Logs redact URL credentials, paths, query strings, and fragments where possible, but users should still avoid entering sensitive values in URLs or settings fields.

Never share logs publicly without reviewing them first.
