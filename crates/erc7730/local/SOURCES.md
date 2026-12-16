# CoW order description

RailOxide maintains [the descriptor](eip712-CoW.json) and [five synthetic
vectors](eip712-CoW.tests.json) under the repository's [MIT licence](../../../LICENSE).
The descriptor covers only the five deployments below. The vectors use
mock token metadata for conformance. The wallet uses its own chain and token
settings. No order was signed or submitted.

## Contract references

The reference is [cowprotocol/contracts at 53cc6b74](https://github.com/cowprotocol/contracts/tree/53cc6b74d455d09d73dd8ae57e06d2a557d8000b).
Each linked deployment directory contains the chain ID in `.chainId` and
the address `0x9008D19f58AAbD9eD0D60971565AA8510560ab41` in
`GPv2Settlement.json`. These agree with the
[CoW deployment list](https://docs.cow.fi/cow-protocol/reference/contracts/core#deployments).

| Chain | ID | Order | Buy asset | Receiver |
| --- | ---: | --- | --- | --- |
| [Ethereum](https://github.com/cowprotocol/contracts/tree/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/deployments/mainnet) | 1 | sell | ETH | owner |
| [BNB Chain](https://github.com/cowprotocol/contracts/tree/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/deployments/bsc) | 56 | buy | BNB | explicit |
| [Polygon](https://github.com/cowprotocol/contracts/tree/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/deployments/polygon) | 137 | sell | POL | owner |
| [Arbitrum One](https://github.com/cowprotocol/contracts/tree/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/deployments/arbitrumOne) | 42161 | buy | WETH | explicit |
| [Base](https://github.com/cowprotocol/contracts/tree/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/deployments/base) | 8453 | buy | ETH | owner |

- [GPv2Signing](https://github.com/cowprotocol/contracts/blob/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/src/contracts/mixins/GPv2Signing.sol#L33-L81)
  binds exactly `Gnosis Protocol`, `v2`, the chain ID and the settlement address.
  [GPv2Order](https://github.com/cowprotocol/contracts/blob/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/src/contracts/libraries/GPv2Order.sol#L26-L48)
  fixes all twelve fields and their order. The signed `bytes32 appData` stays
  visible as a hash. Review does not retrieve the document or infer its contents.
- [Settlement](https://github.com/cowprotocol/contracts/blob/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/src/contracts/GPv2Settlement.sol#L349-L440)
  accepts a block timestamp up to and including `validTo` in Unix seconds.
  For a full sell, the buy quantity is a minimum. For a full buy, the sell
  quantity is a maximum before the fee. The fee is added in the sell asset.
  A partial fill scales the fee by the executed fraction of the fixed side,
  rounding down. The description shows signed full-fill terms. It makes no
  prediction about settlement, total cost or remaining fill.
- [Trade flags](https://github.com/cowprotocol/contracts/blob/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/src/contracts/libraries/GPv2Trade.sol#L108-L125)
  select sell or buy and allow partial fills independently. The balance
  strings select direct ERC-20 or internal Balancer balances on either side.
  Only the sell side permits `external` for Balancer Vault external transfers.
- [Receiver resolution](https://github.com/cowprotocol/contracts/blob/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/src/contracts/libraries/GPv2Order.sol#L102-L126)
  assigns zero to the order owner, which can be a contract. The fixture
  presenter uses the registry convention “Sender” for this marker. Desktop
  shows “Order owner” and the encoded address. [GPv2Transfer](https://github.com/cowprotocol/contracts/blob/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/src/contracts/libraries/GPv2Transfer.sol#L23-L25)
  uses the all-`ee` address for a [native payout](https://github.com/cowprotocol/contracts/blob/53cc6b74d455d09d73dd8ae57e06d2a557d8000b/src/contracts/libraries/GPv2Transfer.sol#L157-L164)
  on the buy side.

## Independent digest source

Each vector's `digest` was produced with [ethers 6.14.3 TypedDataEncoder.hash](https://github.com/ethers-io/ethers.js/blob/v6.14.3/src.ts/hash/typed-data.ts),
independently of RailOxide and Alloy. To reproduce all five from this
directory with that version available, run

```sh
node <<'JS'
const { strictEqual } = require("node:assert")
const { TypedDataEncoder, id, version } = require("ethers")
strictEqual(version, "6.14.3")
for (const { data, digest } of require("./eip712-CoW.tests.json").tests) {
  const { domain, types: { Order }, message } = data
  const signature = TypedDataEncoder.from({ Order }).encodeType("Order")
  strictEqual(id(signature), "0xd5a25ba2e97094ad7d83dc28a6572da797d6b3e7fc6663bd93efb789fc17e489")
  strictEqual(TypedDataEncoder.hash(domain, { Order }, message), digest)
  console.log(domain.chainId, digest)
}
JS
```
