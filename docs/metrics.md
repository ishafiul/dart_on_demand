# Metrics

Each node and the deploy service can tell their numbers to [Prometheus](https://prometheus.io), and to anything else that reads its format (Grafana Alloy, the OpenTelemetry Collector, Datadog's agent, Telegraf). Both are off until you turn them on in `/etc/dod/dod.env`:

```sh
# each node: how apps do
RUNTIME_METRICS_LISTEN=127.0.0.1:9464
# the deploy service: the fleet
API_METRICS_TOKEN=<openssl rand -hex 32>
```

Restart with `systemctl restart dod-node dod-api`.

- **A node** serves `/metrics` on an address of its own, not where apps are. For a Prometheus on another machine, listen on a private address (`10.0.0.2:9464`) and set `RUNTIME_METRICS_TOKEN`: the node doesn't start without one, since the numbers name every app and its traffic. Set one on this machine too if apps may reach its ports, that is without the [apps firewall](isolation.md).
- **The deploy service** serves `/metrics` where the console is, only with the token. The token opens nothing else, and no other token opens the metrics.

```yaml
scrape_configs:
  - job_name: dod-nodes
    static_configs:
      - targets: ["10.0.0.2:9464", "10.0.0.3:9464"]
    authorization:
      credentials: <RUNTIME_METRICS_TOKEN>
  - job_name: dod-api
    scheme: https
    static_configs:
      - targets: ["deploy.example.com"]
    authorization:
      credentials: <API_METRICS_TOKEN>
```

## A node's

`app` is the app's id, like `shop-k3f9x2`. Counters start at 0 when the node does.

| Metric | |
|---|---|
| `dod_app_requests_total{app,status}` | requests answered; `status` is `2xx`, `3xx`, `4xx` or `5xx` |
| `dod_app_request_duration_seconds{app}` | a histogram of how long they took |
| `dod_app_starts_total`, `dod_app_crashes_total`, `dod_app_limit_kills_total`, `dod_app_early_stops_total` | how often a process was started, exited by itself, went over a limit, or was stopped to free memory |
| `dod_app_refused_requests_total` | answered 503 because every copy was [full](isolation.md#too-many-requests) |
| `dod_app_crashing` | 1 while it [keeps crashing](apps.md#when-an-app-crashes) |
| `dod_app_copies`, `dod_app_requests_in_flight`, `dod_app_websockets` | what runs now; 0 copies: it sleeps |
| `dod_app_memory_bytes`, `dod_app_cpu_seconds_total` | its processes' memory and CPU time. CPU is read at each scrape, so what a process used after its last one is missing |
| `dod_app_stored_bytes`, `dod_app_month_kv_writes`, `dod_app_month_queue_messages` | what it stores on this node, and its use of the monthly limits |
| `dod_node_info{version,target}`, `dod_node_uptime_seconds`, `dod_node_paused`, `dod_node_memory_bytes`, `dod_node_cpu_seconds_total` | the node itself |

## The deploy service's

| Metric | |
|---|---|
| `dod_fleet_node_up{node}`, `dod_fleet_node_last_report_timestamp_seconds{node}`, `dod_fleet_node_paused{node}` | which nodes report |
| `dod_alerts{kind}` | [problems](alerts.md) it sees now |
| `dod_backup_age_seconds` | since the last [backup](install.md#backups) that worked |
| `dod_apps`, `dod_teams`, `dod_users` | how many there are |
| `dod_api_requests_total{status}`, `dod_api_info{version}` | the service itself |

Some queries to start with:

```promql
# requests a second, per app
sum by (app) (rate(dod_app_requests_total[5m]))
# the share answered with an error
sum by (app) (rate(dod_app_requests_total{status="5xx"}[5m])) / sum by (app) (rate(dod_app_requests_total[5m]))
# 95 of 100 requests are faster than
histogram_quantile(0.95, sum by (app, le) (rate(dod_app_request_duration_seconds_bucket[5m])))
```

Prometheus notices when a machine is down (`up == 0`), also the deploy service's own, which [alerts](alerts.md) can't.
