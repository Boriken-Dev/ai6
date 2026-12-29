# coqui-peer

Who a peer is and whether we trust it, independent of how the peer authenticates. The crate
has no TLS and no crypto transport. It holds what every authentication method shares: the
`<alg>:<hash>` peer id, a trust store with the pairing flow and key rotation, and a sans-IO
handshake trait that runs over byte streams and message transports alike.

!!! note "Alpha"
    `0.0.0-alpha.1` is a pre-release: the API may change in any release before 1.0.

```toml
coqui-peer = "0.0.0-alpha.1"
```

## The waiting list

A peer that proved its key and was turned away waits for an operator, within bounds: 16 entries a
source (an IPv4 address, or an IPv6 /64), 1000 in all, one new peer a source a second. Two settings
say what a newcomer gets past them:

| Setting | `refuse` (default) | The other choice |
| --- | --- | --- |
| `when_full`: its source holds its share | not recorded | `replace-oldest`: the source's oldest goes |
| `when_total_full`: the list is full | not recorded | `replace-largest-source`: the oldest entry of the source with the most goes |

Neither choice at the total is safe from everyone. Refusing lets strangers from enough networks
fill the list and shut every newcomer out until an operator clears it. Replacing keeps the list
open: a source that floods pushes out its own entries, and a peer alone at its source is kept while
another source holds more. A holder of very many networks can still push out those who wait.

[Pairing](pairing.md) explains how two devices come to trust each other's keys by an
invitation, a PIN or a device flow, and what an attacker can and cannot do in each.

Methods are crates of their own: [`coqui-peer-tls`](https://crates.io/crates/coqui-peer-tls)
is the TLS one, and [`coqui-peer-webcrypto`](https://github.com/Boriken-Dev/coqui-peer-webcrypto)
the one for browsers.

The API reference is on [docs.rs](https://docs.rs/coqui-peer) and under
[Rust API](https://boriken-dev.github.io/coqui-peer/rust/index.html) for `main`. The source,
the API header (`AGENTS.md`) and the changelog are in the
[repository](https://github.com/Boriken-Dev/coqui-peer).
