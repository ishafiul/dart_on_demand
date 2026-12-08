// An app that uses SQLite. sqlite3's build hook downloads libsqlite3 for the
// platform being built for, and `dod deploy` uploads it with the build: the
// node puts it next to the snapshot, so it loads with no setup on the node.
//
// The database is in memory, so each copy of the app has its own and it's
// empty again after the app stops when idle. Keep data that must last in kv,
// durable objects or Postgres.
import 'package:runtime_sdk/runtime_sdk.dart';
import 'package:sqlite3/sqlite3.dart';

final db = sqlite3.openInMemory()
  ..execute('CREATE TABLE visits (path TEXT NOT NULL, at TEXT NOT NULL)');

Future<void> main() => serveApp((req) {
      db.execute("INSERT INTO visits VALUES (?, datetime('now'))", [req.uri.path]);
      final version = db.select('SELECT sqlite_version() AS v').first['v'];
      final rows = db.select(
          'SELECT path, count(*) AS n FROM visits GROUP BY path ORDER BY n DESC, path LIMIT 5');
      return Response.json({
        'sqlite': version,
        'top_paths': [for (final r in rows) {'path': r['path'], 'visits': r['n']}],
      });
    });
