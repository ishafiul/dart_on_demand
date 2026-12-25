# Log drains

The console keeps logs for some days (`API_KEEP_LOGS`). To keep them longer, or search them with those of other systems, send them on to another service as they come in: the console's **Log drains** page. A team's owners choose where the team's logs go, and admins can send every app's; up to 3 places each.

A drain gets either or both of:

- **Output:** what apps print, and their starts, stops and crashes.
- **Requests:** the [request log](logs.md#the-request-log), with visitors' addresses. What an app's `[log]` settings hide or leave out isn't sent either.

## Formats

**OpenTelemetry (OTLP)** over HTTP, as JSON. Grafana Cloud and Loki, Datadog, New Relic, Honeycomb, SigNoz, Axiom, Better Stack and the OpenTelemetry Collector take it. The address is the whole one, usually ending in `/v1/logs`, and the key goes in a header, as the service's own docs say:

```
Authorization: Bearer <key>
```

The app's name is `service.name`, its team `service.namespace`, the node `host.name`, and its id `dod.app_id`. A request has OpenTelemetry's attributes (`http.request.method`, `url.path`, `http.response.status_code`, `client.address`, ...) and `dod.duration_ms`. `dod.kind` is `request`, or the kind of line: `out`, `err`, `start`, `stop`, `crash`, `limit`, `warn`, `skipped`. What an app writes to stderr, crashes and 5xx answers have the level `ERROR`.

**JSON** for a service that takes an array of objects, or your own:

```json
[
  { "time": "2026-05-04T09:12:30.123Z", "level": "info", "message": "order 17 paid", "kind": "out",
    "app": "shop", "app_id": "shop-k3f9x2", "team": "acme", "node": "eu-1" },
  { "time": "2026-05-04T09:12:30.150Z", "level": "info", "message": "GET /cart 200 12.4ms", "kind": "request",
    "app": "shop", "app_id": "shop-k3f9x2", "team": "acme", "node": "eu-1",
    "request": { "http.request.method": "GET", "url.path": "/cart", "http.response.status_code": 200 } }
]
```

## How it's sent

- The deploy service sends what came in every 2 seconds, at most 1000 lines or about 1 MB at once, as a `POST`. A 2xx answer within 10 seconds means it arrived. After a 413 the batch is sent in smaller parts.
- Otherwise the same batch is tried again, after 4 seconds and up to 5 minutes, also after a restart of the deploy service. Nothing is lost for as long as the logs are kept here (an app's output also only up to its newest 20 MB). The page says since when nothing arrives, and why.
- A batch can arrive twice if its answer got lost. `dod.request_id` tells requests apart.
- A new drain gets what comes in from then on, not what is there already.
- Addresses and headers are encrypted with the server's secrets key. The console shows the address without its query, and only the headers' names.
- A team's drain must be `https://` and lead to a public address. Admins' drains can be any address, like a collector on a private network. Redirects aren't followed.
- Compressed requests and OTLP over gRPC or protobuf aren't supported.
