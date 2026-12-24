import 'dart:async';
import 'dart:io';

/// What the watch reads of the app's future calls.
abstract interface class FutureCallTable {
  /// When the first call after [time] is due.
  Future<DateTime?> nextAfter(DateTime time);

  /// How many calls due by [time] aren't done, and how many calls run now, on
  /// any server.
  Future<(int due, int running)> dueBy(DateTime time);
}

/// Tells DOD when the next future call is due, and keeps a run going until
/// Serverpod's own scanner has done the calls that are.
///
/// It leaves the calls to that scanner: `runScheduledFutureCalls()` shuts the
/// manager's scheduler down when it's done, so it works once per process.
class FutureCallWatch {
  FutureCallWatch(
    this._table,
    this._wakeAt, {
    required this.patience,
    this.every = const Duration(seconds: 2),
    this.poll = const Duration(milliseconds: 500),
  });

  final FutureCallTable _table;
  final Future<void> Function(DateTime? time) _wakeAt;

  /// How long a run waits for due calls that nothing takes up. Calls whose
  /// method the app no longer has stay in the table for good.
  final Duration patience;

  /// How often it looks for a new next call, and at a run's calls.
  final Duration every, poll;

  bool _told = false;
  DateTime? _last;
  String? _problem;

  /// Looks for the next call now and from then on.
  Timer start() {
    var busy = false;
    Future<void> look() async {
      if (busy) return;
      busy = true;
      try {
        await tell(DateTime.now().toUtc());
        _problem = null;
      } catch (e) {
        // Said once, not every 2 seconds.
        if (_problem != '$e') stderr.writeln('dod_serverpod: can\'t set when to wake for the next future call: $e');
        _problem = '$e';
      } finally {
        busy = false;
      }
    }

    unawaited(look());
    return Timer.periodic(every, (_) => look());
  }

  /// Asks for a run when the first call after [now] is due, if that changed.
  Future<void> tell(DateTime now, {bool always = false}) async {
    final next = await _table.nextAfter(now);
    if (_told && next == _last && !always) return;
    await _wakeAt(next);
    _told = true;
    _last = next;
  }

  /// One run: until the calls due when it started are done.
  Future<void> run() async {
    final started = DateTime.now().toUtc();
    final still = Stopwatch()..start();
    int? before;
    while (true) {
      final (due, running) = await _table.dueBy(started);
      if (due == 0) break;
      if (running > 0 || due != before) still.reset();
      if (still.elapsed >= patience) {
        stderr.writeln('dod_serverpod: $due due future call(s) not taken up: does the app still have their methods?');
        break;
      }
      before = due;
      await Future<void>.delayed(poll);
    }
    // From its start: a call that came due since gets a run of its own. Those
    // left above are older, so they don't wake the app over and over.
    await tell(started, always: true);
  }
}
