# Frameworks on the node

macOS 27.2.1 (arm64) · 10 CPUs · 17 GB · commit `94db68c` (uncommitted changes) · 2026-12-03 05:26:37 +0600

The load generator runs on the same machine (2 threads), so it competes with the node for CPU. Request log: `all`. Max copies per app: 1. Apps memory budget: node default (75% of RAM).

One app per framework behind the node, 64 connections, 3 s warm-up then 10 s measured per workload. Every framework serves the same bodies; Serverpod has no plain routes on its API server, so `plaintext` is its health check (`GET /`) and `json` its generated `greeting/hello` endpoint.

## Requests a second

| Framework | Workload | req/s | p50 | p90 | p99 | max | failed | copies | node CPU | node RSS | apps CPU | apps RSS |
|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| rust_http | plaintext | 123,391 | 0.50 ms | 0.69 ms | 0.88 ms | 6.77 ms | 0 | 1 | 342% | 68 MB | 75% | 18 MB |
| rust_http | json | 123,629 | 0.50 ms | 0.69 ms | 0.87 ms | 1.47 ms | 0 | 1 | 341% | 69 MB | 78% | 19 MB |
| relic | plaintext | 119,973 | 0.52 ms | 0.72 ms | 0.91 ms | 8.20 ms | 0 | 1 | 330% | 72 MB | 82% | 27 MB |
| relic | json | 119,096 | 0.52 ms | 0.72 ms | 0.92 ms | 4.87 ms | 0 | 1 | 328% | 74 MB | 83% | 27 MB |
| shelf | plaintext | 94,345 | 0.66 ms | 0.94 ms | 1.18 ms | 3.96 ms | 0 | 1 | 268% | 73 MB | 91% | 25 MB |
| shelf | json | 91,643 | 0.67 ms | 0.97 ms | 1.21 ms | 1.82 ms | 0 | 1 | 261% | 75 MB | 92% | 25 MB |
| serverpod | plaintext | 38,803 | 1.62 ms | 1.74 ms | 2.10 ms | 5.39 ms | 0 | 1 | 103% | 60 MB | 132% | 31 MB |
| serverpod | json | 36,465 | 1.74 ms | 1.82 ms | 2.13 ms | 6.20 ms | 0 | 1 | 96% | 60 MB | 130% | 31 MB |

CPU is per core (100% = one core), averaged over the measured window; RSS is the peak. `copies` is the most app processes seen.
