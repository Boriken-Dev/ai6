# coqui-route

Which of several routes to take: what can serve a request, in which order, when to stay and when to try the next. A route is any one
of several ways to the same end.

!!! note "Alpha"
    `0.0.0-alpha.0` is a pre-release: the API may change in any release before 1.0.

## What you say, what it decides

| Kind of routing | A `Route` | What its `Judge` checks | `closeness` | `priority` |
| --- | --- | --- | --- | --- |
| networks | a gateway to a prefix | the destination is in the prefix, the gateway answers | the prefix length | the negative metric |
| models | an account with its models | it offers the model, it has an allowance left | exact name before a pattern | the person's preference |
| gateways to one machine | a gateway | it is up, it still offers the machine | equal | the person's preference |

A decision goes in this order:

1. The `Judge` is asked about each route. One that cannot serve is passed over, with its reason.
2. What runs already stays on its route, unless `Ask::keep` is false.
3. Else the closest fit goes first, then a route in the same group, then the strategies in their order.

## Strategies

| Word | First | Then, when it is the last of the list |
| --- | --- | --- |
| `priority` | the highest priority | the listed order |
| `headroom` | the least used | fewest active, least recently used, priority, the listed order |
| `round_robin` | the one after the last taken; one of weight 3 is taken three times in a row | |
| `least_recent` | the one used longest ago | priority, the listed order |

`["priority", "round_robin"]` prefers one route and spreads over equals. `round_robin` stands alone or last (`check`).

## Trying the next one

`attempt` calls you with a route. Answer `Failed::Next` when that route is at fault, and the next is tried, each at most once. Answer
`Failed::Stop` when every route would lead to the same refusal, or when something was already done that must not be done twice.

The Rust API is under [Rust API](https://boriken-dev.github.io/coqui-route/rust/index.html). The source, the API header
(`AGENTS.md`) and the changelog are in the [repository](https://github.com/Boriken-Dev/coqui-route).
