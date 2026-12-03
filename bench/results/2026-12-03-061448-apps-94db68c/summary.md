# How many apps one node serves

macOS 27.2.1 (arm64) · 10 CPUs · 17 GB · commit `94db68c` (uncommitted changes) · 2026-12-03 06:14:48 +0600

The load generator runs on the same machine (2 threads), so it competes with the node for CPU. Request log: `all`. Sandbox: `auto`. Max copies per app: node default (half the cores). Apps memory budget: node default (75% of RAM).

N copies of the same app, every one under load at once: at least one connection per app (64 minimum), `plaintext` workload, 3 s warm-up then 10 s measured per step. Apps stay running from one step to the next; each step first wakes its new apps, 32 at a time. Idle timeout 300 s, so apps from earlier steps keep running. A step fails when an app never answers under load, over 1.0% of new apps fail to wake or of requests fail, or p99 goes over 1000 ms.

## Result

- **rust_http**: 1000 apps at once (every step passed)

## Steps

| Framework | apps | new apps woken | wake p50 | wake max | req/s | req/s per app | p50 | p99 | failed | running | apps RSS | per app | node RSS | node CPU | apps CPU |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| rust_http | 500 | 500 | 164 ms | 415 ms | 44,920 | 90 | 9.57 ms | 34.2 ms | 0 | 500 | 8534 MB | 17.1 MB | 122 MB | 199% | 523% |
| rust_http | 750 | 250 | 263 ms | 612 ms | 41,541 | 55 | 15.1 ms | 56.9 ms | 0 | 750 | 10519 MB | 14.0 MB | 85 MB | 193% | 491% |
| rust_http | 1000 | 250 | 233 ms | 401 ms | 38,372 | 38 | 21.2 ms | 88.1 ms | 0 | 997 | 12935 MB | 13.0 MB | 110 MB | 188% | 471% |

`running` is the most app processes seen (extra copies of busy apps included). RSS counts pages the apps share once per app, so the apps' real total is lower. CPU is per core (100% = one core), averaged over the measured window. Apps that are asleep use no memory, so a node can hold far more apps than it runs at once: this measures the apps it runs at once.
