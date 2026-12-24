# shelf_queue

A Shelf app that takes orders at once and handles them later, through the `orders` queue in `app.toml`. An order for a unicorn always fails: it is tried 3 times, 5 seconds apart, then moves to the `failed` queue, whose handler notes the error. See [Queues](../../docs/queues.md).

## Endpoints

| Method | Path | What it does |
|---|---|---|
| POST | `/orders` | Takes `{"item": "..."}`, answers 202 with the order's id |
| GET | `/orders/<id>` | What became of it: `waiting`, `shipped ...` or `failed: ...` |

## Deploy

```sh
dod deploy examples/shelf_queue
```

Then, with the address `dod deploy` prints:

```sh
id=$(curl -d '{"item":"tea"}' $URL/orders); sleep 2; curl $URL/orders/$id        # shipped tea (attempt 1)
id=$(curl -d '{"item":"unicorn"}' $URL/orders); sleep 16; curl $URL/orders/$id   # failed: Bad state: out of unicorns
```

## Run it alone

```sh
dart run bin/server.dart   # on PORT, default 8080; the queue is in memory
```
