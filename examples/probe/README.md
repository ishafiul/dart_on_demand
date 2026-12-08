# probe

Tries what a sandboxed app shouldn't be able to do, and reports each as `ok` or `blocked`. For testing the runtime's isolation (see [Isolation and limits](../../docs/isolation.md)).

**Live:** not deployed. A public copy would help someone map the server, so run it locally.

## Endpoints

| Method | Path | What it does |
|---|---|---|
| GET | `/?read=/path` | Reads a file |
| GET | `/?list=/dir` | Lists a directory |
| GET | `/?write=/path` | Creates a file |
| GET | `/?exec=/bin/echo` | Runs a program |
| GET | `/?net=host:port` | Opens a TCP connection |
| GET | `/?sock=/path` | Connects to a Unix socket, e.g. another app's |
| GET | `/?env=NAME` | Reads an environment variable |
| GET | `/?mb=N` | Allocates and holds `N` MB |
| GET | `/whoami` | Its pid, folder, `HOME`, `TMPDIR` and environment variable names |

## Try it

```sh
curl -H 'x-app: probe' '127.0.0.1:8080/?read=/etc/passwd&exec=/bin/echo&env=AWS_SECRET_ACCESS_KEY'   # ./build.sh && ./run.sh
```

Several checks can go in one request: each query parameter is one check.
