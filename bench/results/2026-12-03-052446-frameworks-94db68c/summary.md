# Frameworks on the node

macOS 27.2.1 (arm64) · 10 CPUs · 17 GB · commit `94db68c` (uncommitted changes) · 2026-12-03 05:24:46 +0600

The load generator runs on the same machine (2 threads), so it competes with the node for CPU. Request log: `all`. Max copies per app: node default (half the cores). Apps memory budget: node default (75% of RAM).

One app per framework behind the node, 64 connections, 3 s warm-up then 10 s measured per workload. Every framework serves the same bodies; Serverpod has no plain routes on its API server, so `plaintext` is its health check (`GET /`) and `json` its generated `greeting/hello` endpoint.

## Requests a second

| Framework | Workload | req/s | p50 | p90 | p99 | max | failed | copies | node CPU | node RSS | apps CPU | apps RSS |
|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| rust_http | plaintext | 111,420 | 0.55 ms | 0.76 ms | 1.07 ms | 38.5 ms | 0 | 2 | 340% | 76 MB | 109% | 37 MB |
| rust_http | json | 114,238 | 0.54 ms | 0.74 ms | 0.97 ms | 10.5 ms | 0 | 2 | 341% | 26 MB | 115% | 32 MB |
| relic | plaintext | 119,694 | 0.52 ms | 0.71 ms | 0.88 ms | 5.54 ms | 0 | 2 | 341% | 78 MB | 133% | 47 MB |
| relic | json | 119,484 | 0.52 ms | 0.71 ms | 0.89 ms | 17.7 ms | 0 | 2 | 337% | 79 MB | 138% | 47 MB |
| shelf | plaintext | 110,146 | 0.57 ms | 0.77 ms | 0.98 ms | 2.65 ms | 0 | 3 | 328% | 75 MB | 211% | 63 MB |
| shelf | json | 104,318 | 0.60 ms | 0.81 ms | 1.07 ms | 19.7 ms | 0 | 4 | 332% | 77 MB | 249% | 83 MB |
| serverpod | plaintext | 42,775 | 1.47 ms | 1.67 ms | 1.95 ms | 31.4 ms | 0 | 5 | 211% | 73 MB | 299% | 134 MB |
| serverpod | json | 43,209 | 1.47 ms | 1.61 ms | 1.80 ms | 3.16 ms | 0 | 5 | 215% | 73 MB | 331% | 137 MB |

## Cold start

Time from the request to the answer for an app that wasn't running, each a new app, one at a time.

| Framework | samples | p50 | p90 | max | failed | one idle app |
|---|--:|--:|--:|--:|--:|--:|
| rust_http | 10 | 18.8 ms | 18.9 ms | 22.4 ms | 0 | 14.7 MB |
| relic | 10 | 22.4 ms | 22.5 ms | 52.6 ms | 0 | 16.8 MB |
| shelf | 10 | 22.4 ms | 22.5 ms | 22.5 ms | 0 | 15.3 MB |
| serverpod | 10 | 23.3 ms | 26.1 ms | 71.1 ms | 0 | 21.7 MB |

CPU is per core (100% = one core), averaged over the measured window; RSS is the peak. `copies` is the most app processes seen.
