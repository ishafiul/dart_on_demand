# busy

Burns CPU and holds memory on request, for watching the runtime's limits, its memory and CPU stats, and extra copies of a busy app (see [Isolation and limits](../../docs/isolation.md)).

**Live:** not deployed. Anyone could use a public copy to load the server, so run it locally.

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/?ms=500` | Burns CPU for `ms` milliseconds |
| GET | `/?mb=50` | Allocates `mb` MB and keeps it until the app stops |

## Try it

```sh
curl -H 'x-app: busy' '127.0.0.1:8080/?ms=3000&mb=50'   # ./build.sh && ./run.sh
```
