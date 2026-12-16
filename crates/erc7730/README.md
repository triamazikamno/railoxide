# ERC-7730 calldata and typed signature descriptions

The library evaluates the checked-in [typed Alloy decoders](generated/decoders.rs)
and [compiled display plans](generated/registry.msgpack) offline. It returns
typed fields and inferred children. For EIP-712, the separate
[typed index](generated/typed.msgpack) selects a plan by signed chain,
verifier and type hash. The evaluator checks the domain constraints and
reachable declarations before reading Alloy's coerced members by position.
Descriptions can be wrong or incomplete. The compiler and
fixture presenter are maintainer examples. Neither runs during normal builds.

## Reproduce the registry

Use the [Ethereum ERC-7730 registry](https://github.com/ethereum/clear-signing-erc7730-registry)
checkout at the commit in [SOURCES.md](generated/SOURCES.md). The registry
contributors released these descriptions under CC0 1.0. Preserve the upstream
file bytes, including line endings. With the locked Cargo dependencies cached,
run from the workspace root on Linux with Python 3.11 or later.

```sh
REGISTRY=/path/to/clear-signing-erc7730-registry
crates/erc7730/update.py "$REGISTRY" --check
cargo build --offline --locked -p erc7730
```

The check regenerates the candidate, links it into the standalone runner in
a temporary workspace and compares every output byte with `generated/`. To
run both conformance suites against the currently bundled data, use

```sh
cargo run --offline --locked -p erc7730 --example conformance -- "$REGISTRY" /tmp/coverage.tsv
```

[coverage.tsv](generated/coverage.tsv) records one row per effective format,
even when several descriptors share the same plan. A paired suffix pass means
the production evaluator rejected the original call and preserved its bytes,
and a strictly decoded exact prefix matched the complete expected output in
the runner. Only the runner tests shorter inputs. The [case-specific
corrections](examples/conformance/input.rs) reproduce the original defect
and are tied to the fixture digest. Supplemental checks use canonical calls
for formats without fixture evidence.

## Typed signatures at 39ec5423

[Typed coverage](generated/typed-coverage.tsv) lists each deployment and type
hash, its descriptor, zero-based test indices, supplemental check and wallet
eligibility. There are 1,809 upstream mappings across 182 effective formats
(105 distinct signatures). All 309 upstream cases passed, including five
“Sender” placeholders and twelve examples with corrected wording. Desktop
order review shows “Order owner” with the signed zero address because the signer and owner can differ.
For 1inch Aggregation Router V6, the compiler adds the missing zero-address
marker to the raw `Order.receiver` field to match
[`OrderLib.getReceiver`](https://github.com/1inch/limit-order-protocol/blob/master/contracts/OrderLib.sol#L82-L89).

Permit2 [stores the inclusion timestamp](https://github.com/Uniswap/permit2/blob/main/src/libraries/Allowance.sol#L21)
for a zero allowance expiration. Spending remains possible [until the timestamp advances](https://github.com/Uniswap/permit2/blob/main/src/AllowanceTransfer.sol#L69),
even across blocks. A zero [Wyvern order expiration](https://github.com/ProjectWyvern/wyvern-ethereum/blob/master/contracts/exchange/SaleKindInterface.sol#L34-L54)
means no time limit. The compiler marks only these expiration fields.

A delegated call uses the [calling contract’s storage and address](https://docs.soliditylang.org/en/latest/introduction-to-smart-contracts.html#delegatecall-and-libraries).
Review retains the code target, authority warning and calldata. Decoding stops
there because even nested bindings can depend on the execution address.

Wyvern [applies the signed replacement mask at settlement](https://github.com/ProjectWyvern/wyvern-ethereum/blob/master/contracts/exchange/ExchangeCore.sol#L644-L677).
If any bit is set, the asset call stays inspectable as a template. Both registry
and built-in decoding are skipped for that child. Empty and all-zero masks
leave the call fixed.

For 1inch orders, the compiler labels `takingAmount` as a reference amount.
Custom getters can change the proceeds in [v2](https://github.com/1inch/limit-order-protocol/blob/v2/contracts/OrderMixin.sol#L205-L245)
and [Router V6](https://github.com/1inch/limit-order-protocol/blob/master/contracts/OrderLib.sol#L134-L154).

The four UniswapX witness formats identify a Permit2 transfer. The signed
spender may be any address, even when it matches the witness reactor.
[Permit2](https://github.com/Uniswap/permit2/blob/main/src/SignatureTransfer.sol#L28-L62)
authenticates the witness without enforcing its outputs, so each output carries
that qualification. For Dutch and Exclusive Dutch orders, the compiler labels the
[starting input](https://github.com/Uniswap/UniswapX/blob/main/src/lib/DutchDecayLib.sol#L120-L129)
separately from the signed Permit2 approval. V2 shows the base starting input
because a [cosigner can lower it](https://github.com/Uniswap/UniswapX/blob/v2.0.0/src/reactors/V2DutchOrderReactor.sol#L75-L78).
The runner corrects the wording of four 1inch and eight UniswapX examples.
It still compares every amount and recipient in order.

Velora Delta V2 uses the same-chain description only when the signed
destination chain matches the domain. For a bridge fill, the
[origin token and amount](https://github.com/VeloraDEX/sdk/blob/master/src/methods/delta/types.ts#L188-L197)
cannot describe the destination token and scaling. These orders retain generic
review. Supplemental same-chain checks set both chain IDs to the deployment.

The fixtures directly exercise 202 mappings. For the other 1,607 the runner
replays a fixture on the indexed deployment or checks ordered sample fields
for one of six Ledger Multisig formats without fixtures. Rarible's chainless,
salted fixture must miss in wallet lookup. The runner checks its original
fields separately and tests deployment dispatch with a supplemental replay.
SafeTx cases check implementation addresses only. An unlisted proxy stays
generic. Wallet admission, built-in permit precedence and display limits still
apply independently of the field checks.

The [MIT-licensed local CoW descriptor](local/SOURCES.md) adds five mappings.
Each requires its own passing order vector and independent signing digest.
Before changing it, repeat the contract and vector review documented there.
If a new upstream snapshot covers the same deployment and signed type, the
compiler stops. Compare the signed terms and fixtures, reconcile the sources
and remove the duplicate before publishing. There is no override order.

## Calldata at 39ec5423

All 3,320 cases across 604 descriptors are accounted for. The runner compares
the complete output, including the ordering of repeated fields and nested
intents. It requires zero failures and zero skips.

| Check | Cases | Evidence |
| --- | ---: | --- |
| Ordinary | 2,996 | Includes three signed legacy envelopes that appeared to be deployment mismatches in the feasibility inventory. Reading signature `v` as a chain ID caused the discrepancy. Alloy decodes Bedrock on chain 4200 and WETH on chains 8453 and 10. |
| Paired suffix | 311 | Each original call stays opaque. Strict prefix checks supply the only fixture evidence for 257 formats. |
| Paired nested suffix | 1 | In Across Ethereum SpokePool's two-deposit multicall the second deposit ends in `1dc0de006473c0de`. The original tree retains the first deposit and all bytes of the opaque second one. The runner checks the second prefix against the full nested expectation. |
| Corrected input | 11 | Alloy rejects a leading zero in the EIP-1559 value of four Wormhole CircleIntegration and seven TokenBridge cases. Changing that single RLP byte from `00` to `80` gives canonical zero and leaves the calldata intact. |
| Corrected expectation | 1 | Kiln's Create and Stake forwards 33,200,000,000,000,000,000 wei through `amountPath: @.value`. The nested batch deposit requires “Total ETH sent” first. Its separate per-validator argument also happens to be 33.2 ETH. |

The corrected inputs exercise 11 more formats than the feasibility count.
Fixtures cover 2,617 effective formats. The other 684 use canonical samples,
356 in tested descriptors and 328 across all 69 descriptors without fixtures.
The samples exercise dispatch and bindings. Focused expectations cover packed
paths, negative indices, scaling, enums and interpolation.

## Adopt a new revision

1. Review the upstream changes and licence. Inventory all indexed deployments,
   includes, effective formats, ABI shapes and v2 fixtures. Update `REVISION`,
   `PIN` and the inventory checks in [the compiler](examples/compile/main.rs).
   Update `FIXTURES` and the independently established coverage counts in
   [the runner](examples/conformance/main.rs). Reinvestigate every correction
   against the new bytes, descriptor and rules before carrying it forward.
   Review every typed `senderAddress` marker, including compiler corrections.
   The wallet labels these as “Order owner” because all current uses mark
   order receivers. Revisit that label if a new use has different semantics.
2. Check the input digests independently. For each upstream set, hash files once in
   ascending order of their registry-relative slash paths. Feed SHA-256 the
   UTF-8 path, a NUL byte, the file length as an unsigned big-endian 64-bit
   integer and the exact file bytes. The registry set contains
   `index.calldata.json` or `index.eip712.json`, its descriptors and their local
   includes. Each fixture set contains the corresponding indexed descriptors'
   `testsv2/*.tests.json` files. Update the typed pins in
   [the loader](examples/compile/source/typed.rs) and
   [the runner](examples/conformance/typed.rs). The mapping digest covers
   tab-separated decimal chain ID, lowercase 0x verifier, lowercase 0x type
   hash, primary type and path with an LF per row, sorted by numeric chain,
   verifier and hash. Hash the local descriptor and vector file separately
   using SHA-256 on their exact bytes.
3. Run `crates/erc7730/update.py "$REGISTRY"`. The compiler compares two
   compilations. The runner must pass all fixture and supplemental checks
   twice with identical coverage. The script exchanges the verified directory
   with `generated/` in one Linux `renameat2` operation. Keep `target/` and
   the crate on the same filesystem. A failed gate leaves the shipped set
   intact. Resolve unsupported semantics or discrepancies before retrying.
4. Repeat the reproduction check and run `cargo test --locked --offline -p erc7730 --all-targets`.
   Inspect the per-format report and changes in build size, latency and resource
   use. Check in the compiler, runner and complete generated directory together.
   Roll them back together if the new revision cannot ship.
