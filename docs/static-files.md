# Static files

An app can ship a folder of static files with each version: HTML pages, a favicon, images, CSS, a Swagger or Scalar page. The node serves them itself, **without waking the app**: a page view or a favicon doesn't cost a cold start, and the files don't count against the app's memory.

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

Each response has a `Content-Type` from the file's extension and an `ETag`, so a browser that has the file gets a quick `304 Not Modified`. `Cache-Control: public, max-age=0, must-revalidate` makes browsers check every time, which the ETag keeps cheap; a deploy shows up at once.

## What goes in

- Regular files only. A link (symlink) stops the deploy: copy the file in.
- Hidden files and folders (`.git`, `.DS_Store`) are left out, all but `.well-known`.
- At most 10,000 files, 25 MB per file and 100 MB in all.
- `assets` must be a folder inside the project. `"."` isn't allowed: it would publish the source.

The same folder always packs to the same bundle, so deploying again without changing a file uploads nothing.

## Swagger and Scalar

API reference pages load their scripts from a CDN, so they work as they are. Serve the page as a static file and the OpenAPI document from the app, or both from the app; packages like `dox_openapi` already do the latter.

## Where they're kept

The bucket keeps each bundle once by hash in `assets/<sha256>.tar`, next to the builds. A node downloads the bundle of every live version when it's deployed, checks its hash, and unpacks it into `<RUNTIME_CACHE>/assets/<sha256>/`. Bundles that are no longer live are removed from the cache after a week, like builds.
