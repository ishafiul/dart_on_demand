# Make a new app

Ask what the app has to do, then pick the smallest thing that does it.

| The app is | Use |
|---|---|
| a few endpoints or an API | Shelf with `bindApp()` |
| one handler, no routing | the SDK's `serveApp` |
| file-based routes | Dart Frog |
| a large backend with an ORM and generated clients | Serverpod |
| only pages, or a front-end build | a static site, no server |
| a Flutter app for the browser | `dod deploy` in the Flutter project |

If the user already likes a framework, use that one: all of them work ([convert](convert.md) has the line each needs).

## Start with `dod init`

```sh
dod init my_api --template shelf   # or plain (one handler), or site (files only)
cd my_api
```

It writes the files below and an `app.toml` with every common setting as a comment. The folder's name becomes the app's name. In a project that is there already, `dod init` only adds the `app.toml`.

## A Shelf API

`pubspec.yaml`. The SDK isn't on pub.dev, so it comes from git. `name` becomes the app's name:

```yaml
name: my_api
publish_to: none
environment:
  sdk: ^3.14.0
dependencies:
  runtime_sdk:
    git: { url: https://github.com/ishafiul/dart_on_demand.git, path: sdk }
  shelf: ^1.4.0
  shelf_router: ^1.1.4
```

`bin/server.dart`:

```dart
import 'dart:convert';

import 'package:runtime_sdk/runtime_sdk.dart' show bindApp;
import 'package:shelf/shelf.dart';
import 'package:shelf/shelf_io.dart' as shelf_io;
import 'package:shelf_router/shelf_router.dart';

Future<void> main() async {
  final router = Router()
    ..get('/', (Request r) => Response.ok('ok'))
    ..get('/users/<id>', (Request r, String id) =>
        Response.ok(jsonEncode({'id': id}), headers: {'content-type': 'application/json'}));

  final handler = const Pipeline().addMiddleware(logRequests()).addHandler(router.call);
  shelf_io.serveRequests(await bindApp(), handler);
}
```

`bindApp()` serves the socket the server gives the app, and on this machine `PORT` or 8081. It also stops cleanly when the app is told to.

## One handler

```dart
import 'package:runtime_sdk/runtime_sdk.dart';

Future<void> main() => serveApp((req) => Response.ok('hello'));
```

`req` has `method`, `uri`, `headers`, `text()` and `bytes()`. `Response` has `Response.ok(body)`, `Response.json(data)` and `Response.notFound()`. This `Response` isn't Shelf's: import only one of the two.

## A static site

A folder of files, with no `pubspec.yaml`:

```sh
dod deploy ./site
dod deploy ./dist --name shop --spa   # a front-end build with its own router
```

The node serves the files itself and no process ever runs, so it can't have env, cron jobs or queues.

## A Flutter web app

```sh
flutter create --platforms web .   # only if web/ is missing
dod deploy
```

It runs `flutter build web --release` and deploys the result as a single-page app. Values the app needs come at build time: `dod env` doesn't reach a browser app.

## With storage

Ask what must be kept, and pick from [features](features.md): KV for values by key, a durable object for exact counts or one shared room, Postgres for relations and queries, a queue for slow work. KV needs `app.toml`:

```toml
[[kv]]
binding = "NOTES"
```

and `dod_platform` in `pubspec.yaml`:

```yaml
dependencies:
  dod_platform:
    git: { url: https://github.com/ishafiul/dart_on_demand.git, path: dod_platform }
```

Without the server (`dart run`, tests), `Kv` keeps data in memory, so the app runs on this machine without setup.

## Run it, then deploy

```sh
dart pub get && dart analyze
PORT=8081 dart run bin/server.dart     # and: curl localhost:8081/
dod deploy                             # prints its address
curl https://my_api-k3f9x2.example.com/
dod logs --errors                      # needs dod login --data
```

The entry file is `bin/server.dart`, `bin/main.dart` or `bin/<name>.dart`, or what `--entry` says. In the terminal, `dod deploy` works on the current folder; the tool takes `dir`.

If the user is in several teams, the first deploy needs `--team`: ask which one.

Working apps for each framework and feature: https://github.com/ishafiul/dart_on_demand/tree/main/examples
