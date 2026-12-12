# ERC-7730 calldata descriptions

The library evaluates the checked-in [typed Alloy decoders](generated/decoders.rs)
and [compiled display plans](generated/registry.msgpack) offline. It returns
typed fields and inferred children. A description is a community interpretation
of the call, never evidence of its effects or authority. The compiler and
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
run just the conformance suite against the currently bundled data, use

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

## Results for 39ec5423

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
2. Check both input digests independently. For each set, hash files once in
   ascending order of their registry-relative slash paths. Feed SHA-256 the
   UTF-8 path, a NUL byte, the file length as an unsigned big-endian 64-bit
   integer and the exact file bytes. The registry set contains
   `index.calldata.json`, its descriptors and their local includes. The
   fixture set contains the indexed descriptors' `testsv2/*.tests.json` files.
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
