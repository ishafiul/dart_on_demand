# flutter_web

A Flutter web app, deployed as a static site: `dod deploy` runs `flutter build web` and uploads `build/web`. The node serves the files itself and never starts a process, so the app uses no memory at all.

It uses path URLs (`/hello/dart`, not `/#/hello/dart`). Flutter apps deploy as single-page apps, so a page the browser asks for that has no file, such as a deep link or a reload, gets `index.html`, and the app's router shows the page. See [Static sites](../../docs/static-files.md#static-sites).

**Live:** [flutter-web-uk3u3t.craftiq.studio](https://flutter-web-uk3u3t.craftiq.studio)

## Pages

| Path | What it shows |
|---|---|
| `/` | A counter, and a box that opens `/hello/<name>` |
| `/hello/<name>` | A greeting read from the address: open or reload it directly |
| `/about` | How the deploy works |
| anything else | A not-found page, shown by the app |

## Try it

```sh
curl -H 'accept: text/html' https://flutter-web-uk3u3t.craftiq.studio/hello/dart   # index.html: a page
curl -I https://flutter-web-uk3u3t.craftiq.studio/main.dart.js                     # 200: a file
curl -I https://flutter-web-uk3u3t.craftiq.studio/missing.js                       # 404: not a page
```

## Deploy

```sh
dod deploy examples/flutter_web
```

It needs Flutter (from `$FLUTTER_ROOT`, else `PATH`). The first deploy prints the app's address.

## Run it alone

```sh
flutter run -d chrome
```
