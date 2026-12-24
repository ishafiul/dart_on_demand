import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'objects.dart' show askNode, onNode, serveNodeEvents;

/// Does one run's work. The run lasts until the returned future completes; if
/// it throws, the run failed and is tried again.
typedef CronHandler = FutureOr<void> Function(CronRun run);

/// The node refused [CronJobs.runAt]: 404 if the app's live settings have no
/// such job.
class CronException implements Exception {
  CronException(this.status, this.message);

  final int status;
  final String message;

  @override
  String toString() => 'CronException($status): $message';
}

/// One run of a `[[cron]]` job.
class CronRun {
  CronRun._(this.name, this.schedule, this.scheduledTime, this.attempt);

  /// The job's `name` in the app's settings.
  final String name;

  /// Its `schedule`, such as `0 3 * * *`.
  final String schedule;

  /// When the run was due, in UTC. The same on every attempt, so it can name
  /// the run: a run can, rarely, happen twice (its server died just as it
  /// ended), and work that must not repeat can check for it.
  final DateTime scheduledTime;

  /// 1, or more when earlier attempts at this run failed.
  final int attempt;

  final List<Future<void>> _more = [];
  bool _retry = true;

  /// Don't try this run again if it fails.
  void noRetry() => _retry = false;

  /// Keeps the run going until [work] is done too, for work the handler
  /// starts but doesn't await. If it fails, so does the run.
  void waitUntil(Future<void> work) {
    work.ignore(); // awaited, with its error, once the handler is done
    _more.add(work);
  }
}

/// The app's `[[cron]]` jobs:
///
/// ```toml
/// [[cron]]
/// name = "cleanup"
/// schedule = "0 3 * * *" # every day at 03:00 UTC
/// ```
///
/// ```dart
/// Future<void> main() async {
///   CronJobs.on('cleanup', (run) async {
///     await deleteOldRows();
///   });
///   // ...then start your server as usual
/// }
/// ```
///
/// DOD starts the app for a run if it sleeps, and keeps it up until the
/// handler is done. Each run happens on one server, however many the app has,
/// and a job never runs twice at once.
///
/// Run anywhere else (`dart run`, tests), nothing is scheduled: call [trigger].
abstract final class CronJobs {
  static final Map<String, CronHandler> _handlers = {};
  static final Set<String> _running = {};
  static bool _noted = false;

  /// How long a run waits for its handler: an app may still be setting up
  /// when its first request arrives.
  static const _handlerWait = Duration(seconds: 10);

  /// Runs [handler] for the job called [name]. Call it when the app starts,
  /// before serving, once for each job without a `path`.
  static void on(String name, CronHandler handler) {
    _handlers[name] = handler;
    if (!serveNodeEvents() && !_noted) {
      _noted = true;
      stderr.writeln('dod_platform: not run by DOD, so cron jobs run only when CronJobs.trigger is called');
    }
  }

  /// Whether DOD runs this app: if not, nothing is scheduled.
  static bool get scheduled => onNode;

  /// Asks for a run of the job at [time] too, besides its schedule: for work
  /// that is due at times only the app knows, such as rows in its database.
  /// The app can sleep until then. If [time] has passed, the job runs now.
  ///
  /// There is one such time per job: asking again replaces it, and null takes
  /// it back. A run that starts later than it, for whatever reason, covers it.
  /// Does nothing when DOD doesn't run the app.
  static Future<void> runAt(String name, DateTime? time) async {
    if (!onNode) return;
    final path = '/cron/${Uri.encodeComponent(name)}';
    for (var left = 3;; left--) {
      final (status, body) =
          time == null ? await askNode('DELETE', path) : await askNode('PUT', '$path?at=${time.millisecondsSinceEpoch}');
      if (status == 204) return;
      // One change a second; or the job is moving between servers.
      if ((status == 429 || status == 503) && left > 0) {
        await Future<void>.delayed(const Duration(milliseconds: 1100));
        continue;
      }
      var message = body;
      try {
        message = (jsonDecode(body) as Map)['error'] as String;
      } catch (_) {}
      throw CronException(status, message);
    }
  }

  /// Runs a job now, in this process, and completes when it's done: for
  /// tests and local runs. Throws what the handler throws; nothing is
  /// retried.
  static Future<void> trigger(String name, {DateTime? scheduledTime, int attempt = 1}) {
    final handler = _handlers[name];
    if (handler == null) throw StateError('no handler for cron job "$name": call CronJobs.on("$name", ...)');
    if (_running.contains(name)) throw StateError('cron job "$name" is still running');
    return _run(handler, CronRun._(name, '', (scheduledTime ?? DateTime.now()).toUtc(), attempt));
  }

  /// In a zone of its own, so an error in work nobody awaits fails the run
  /// instead of stopping the whole app.
  static Future<void> _run(CronHandler handler, CronRun run) async {
    _running.add(run.name);
    final done = Completer<void>();
    (Object, StackTrace)? stray;
    runZonedGuarded(() async {
      try {
        await handler(run);
        // More may be added while waiting.
        for (var i = 0; i < run._more.length; i++) {
          await run._more[i];
        }
        done.complete();
      } catch (e, s) {
        done.completeError(e, s);
      }
    }, (e, s) {
      if (done.isCompleted) {
        stderr.writeln('cron ${run.name}: an error after the run ended: $e\n$s');
      } else {
        stray ??= (e, s);
      }
    });
    try {
      await done.future;
      if (stray case (final e, final s)) Error.throwWithStackTrace(e, s);
    } finally {
      _running.remove(run.name);
    }
  }
}

/// A run the node sent on the app's object socket.
Future<void> handleCron(HttpRequest r) async {
  final h = r.headers;
  final run = CronRun._(
    h.value('x-dod-cron') ?? '',
    h.value('x-dod-cron-schedule') ?? '',
    DateTime.fromMillisecondsSinceEpoch(int.parse(h.value('x-dod-cron-time') ?? '0'), isUtc: true),
    int.parse(h.value('x-dod-cron-attempt') ?? '1'),
  );
  await r.drain<void>();
  void fail(int status, String message, {required bool retry}) {
    r.response
      ..statusCode = status
      ..headers.set('content-type', 'application/json')
      ..write(jsonEncode({'error': message}));
    if (!retry) r.response.headers.set('x-dod-cron-no-retry', '1');
  }

  final waited = Stopwatch()..start();
  while (!CronJobs._handlers.containsKey(run.name) && waited.elapsed < CronJobs._handlerWait) {
    await Future<void>.delayed(const Duration(milliseconds: 50));
  }
  final handler = CronJobs._handlers[run.name];
  if (handler == null) {
    fail(501, 'the app has no handler for it: call CronJobs.on(\'${run.name}\', ...) when it starts', retry: false);
  } else if (CronJobs._running.contains(run.name)) {
    // The node gave up on that one at the job's timeout.
    fail(409, 'the run before it is still going', retry: false);
  } else {
    try {
      await CronJobs._run(handler, run);
      r.response.statusCode = 204;
    } catch (e, s) {
      stderr.writeln('cron ${run.name} failed: $e\n$s');
      fail(500, '$e', retry: run._retry);
    }
  }
}
