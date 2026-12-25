# Static files

An app can ship a folder of static files with each version: HTML pages, a favicon, images, CSS, a Swagger or Scalar page. The node serves them itself, **without waking the app**: a page view or a favicon doesn't cost a cold start, and the files don't count against the app's memory. An app can also be only files, with no server: see [Static sites](#static-sites).

Name the folder in `app.toml`, next to `pubspec.yaml`:

```toml
assets = "public"
```

```text
myapp/
  app.toml
  pubspec.yaml
  bin/server.dart
  public/
    index.html        ->  /
    favicon.ico       ->  /favicon.ico
    docs/index.html   ->  /docs/  (and /docs redirects there)
    css/site.css      ->  /css/site.css
```

`dod deploy` packs the folder and uploads it with the build. Each version has its own files, so a rollback brings back the files of that version too.

## How requests are answered

- A `GET` or `HEAD` whose path names a file gets the file, from the node's disk.
- `/` and paths ending in `/` get that folder's `index.html`. A folder asked for without the slash (`/docs`) redirects to `/docs/`, so relative links in its page work.
- Everything else goes to the app: other methods, paths no file has, and the app's own routes. So `/api/...` stays the app's, and so does `/` when there's no `index.html`.
- Files are found by their exact path; there's no `/about` for `about.html`.

Each response has a `Content-Type` from the file's extension and an `ETag`, so a browser that has the file gets a quick `304 Not Modified`. `Cache-Control: public, max-age=0, must-revalidate` makes browsers check every time, which the ETag keeps cheap; a deploy shows up at once. A [`_headers`](#headers) file changes any of these.

### Compression

The node makes a gzip copy of each file that gets smaller (text, scripts, JSON, SVG, WebAssembly; from 1 KB) when it unpacks a deploy, and sends it to every browser that takes gzip. There is nothing to set up. A few seconds after a big deploy, until the copies are made, files go out as they are. The compressed answer has its own `ETag` and `Vary: accept-encoding`, so caches keep both apart.

To send a file as it is, or when it's compressed already, name `Content-Encoding` in a [`_headers`](#headers) rule: `! Content-Encoding`, or `Content-Encoding: br` for a file you compressed with Brotli yourself.

What your Dart app answers isn't compressed by the node.

### Parts of a file

A request with a `Range` header gets only that part (`206 Partial Content`). Safari needs this to play video, other browsers use it to skip ahead, and downloads can go on where they broke off. With `If-Range`, a part comes only while the file's version is still the same; after a deploy the whole new file does. Asked for several parts at once, the node sends the whole file. Parts are never compressed.

## What goes in

- Regular files only. A link (symlink) stops the deploy: copy the file in.
- Hidden files and folders (`.git`, `.DS_Store`) are left out, all but `.well-known`.
- At most 10,000 files, 25 MB per file and 100 MB in all.
- `_headers` and `_redirects` at the top of the folder are [rules](#headers), not files to serve.
- `assets` must be a folder inside the project. `"."` isn't allowed: it would publish the source.

The same folder always packs to the same bundle, so deploying again without changing a file uploads nothing.

## Static sites

An app can be only files, with no Dart server: a plain HTML site, the output of a front-end build, or a Flutter web app. The node serves it and never starts a process, so it costs no memory at all.

```sh
dod deploy ./site                 # a folder of files (no pubspec.yaml): the folder is the site
dod deploy ./dist --name shop     # the app name defaults to the folder's name
dod deploy ./dist --spa           # a single-page app (see below)
dod deploy ./my_flutter_app       # a Flutter app: runs flutter build web, deploys build/web
```

- **A folder** is the site as it is, all but its own `app.toml`. To serve a folder inside it instead, set `assets = "dist"` in that `app.toml`.
- **A Flutter app** (its pubspec has `sdk: flutter`) is built with `flutter build web --release`, and `build/web` is deployed as a single-page app. It needs the web platform: `flutter create --platforms web .` adds it. Flutter comes from `$FLUTTER_ROOT`, else `PATH`.
- A request no file answers gets `404 Not Found`, with the site's own `404.html` when it has one. Methods other than `GET` and `HEAD` get `405`.
- The limits above apply (100 MB in all), and so does everything else on this page: ETags, rollbacks, the cache.

## Single-page apps

A single-page app has one `index.html` and its own router in the browser, so `/users/42` has no file of its own. With `spa = true` in `app.toml` (or `dod deploy --spa`), a page the browser asks for that no file has gets `index.html`, and the app's router shows it.

```toml
spa = true
```

Only pages: the request's `Accept` header has `text/html`, which browsers send when they load a page. A script, an image or an API call to a path with no file still gets 404 on a static site, or goes to the app when there is one. So a Dart server can ship its own single-page front end: files and pages from `public/`, and `fetch('/api/...')` to the app.

Flutter apps get `spa = true` unless their `app.toml` says `spa = false`.

## Headers

A file called `_headers` at the top of the folder sets headers on the files the node serves. The format is the one Cloudflare and Netlify use: a path, then its headers, indented.

```text
# Every file
/*
  X-Frame-Options: DENY
  Referrer-Policy: no-referrer

# Files with a hash in their name never change: keep them for a year
/static/*
  Cache-Control: public, max-age=31536000, immutable
```

- **In a path,** one `*` matches anything, and `:name` matches one part. A value can use what they matched: `:splat` is the `*`.
- **A rule for one host** starts with `https://`: `https://shop.example.com/*`. It has no port, and also matches plain HTTP.
- **A header you set** replaces the node's own. `! Name` on a line removes one.
- **When several rules match,** all of them count, and a header that two of them set gets both values, joined with a comma. For `Cache-Control` that is rarely what you want: put `! Cache-Control` above the new value. Rules apply in the order of their paths, sorted, not in the order of the file, so `/*` comes before `/static/*`.
- **They cover** files and a static site's 404 page (which doesn't take a `Cache-Control`, so a missing file isn't remembered). They don't cover redirects, or what your Dart app answers: set those headers in the app.

A Flutter web app built with `--wasm` needs these two to use more than one thread. Put the file in `web/`, and Flutter copies it into the build:

```text
/*
  Cross-Origin-Opener-Policy: same-origin
  Cross-Origin-Embedder-Policy: credentialless
```

Safari doesn't know `credentialless` and stays on one thread. `require-corp` works there too, but then every file from another site has to allow it.

## Redirects

A file called `_redirects`, also at the top of the folder, moves addresses. Each line has the old path, the new address and, if it isn't 302, a status:

```text
/home            /                               301
/blog/*          https://blog.example.com/:splat 301
/products/:id    /shop?item=:id
/news/*          /archive/:splat                 200
```

- **Status:** 301, 302, 303, 307 or 308. With 200 the address stays and the visitor sees the file at the new path, which must be on the same site.
- **The first line that matches counts,** before any file is looked for. With a Dart server, it also counts before the app, for every method, and the app isn't woken: keep the paths narrow enough to leave its routes alone.
- **The query is kept** (`/home?a=1` goes to `/?a=1`), unless the new address has its own.
- A line that leads back to the page asked for is passed over, so `/* /closed.html` sends everyone to `/closed.html` and still shows it.
- For a single-page app, use [`spa = true`](#single-page-apps), not `/* /index.html 200`, which would answer scripts and images with the page too.
- Matching by query, country, language or cookie isn't supported.

A mistake in either file stops the deploy and names the line. At most 100 header rules with 50 headers each, 2,000 redirects, and 100 more with a `*` or `:name`. A pattern has at most 10 `:name`s, with something between them (`/:a-:b`, not `/:a:b`). A header or address that a request makes longer than 16 KB is left out, as are headers past 32 KB in all. A site with rules answers 414 to a path over 4,096 characters.

## Swagger and Scalar

API reference pages load their scripts from a CDN, so they work as they are. Serve the page as a static file and the OpenAPI document from the app, or both from the app; packages like `dox_openapi` already do the latter.

## Where they're kept

The bucket keeps each bundle once by hash in `assets/<sha256>.tar`, next to the builds. A node downloads the bundle of every live version when it's deployed, checks its hash, and unpacks it into `<RUNTIME_CACHE>/assets/<sha256>/`, with the gzip copies in `<sha256>.gz/` next to it. Large files are read from there while they're sent, not into memory. Bundles that are no longer live are removed from the cache after a week, like builds.
