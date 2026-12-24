import 'dart:async';
import 'dart:io';

import 'package:dod_platform/dod_platform.dart';
import 'package:serverpod/protocol.dart';
import 'package:serverpod/serverpod.dart';

import 'watch.dart';

/// Wakes the app for its future calls.
extension DodFutureCalls on Serverpod {
  /// Has DOD start the app when a future call is due, and keep it up until
  /// the call is done. Call it once, after `start()`:
  ///
  /// ```dart
  /// await pod.start();
  /// pod.wakeForFutureCalls();
  /// ```
  ///
  /// It needs a job of this name in the app's settings. Its schedule is only
  /// a safety net, for calls this app didn't see being added:
  ///
  /// ```toml
  /// [[cron]]
  /// name = "future-calls"
  /// schedule = "0 * * * *"
  /// ```
  ///
  /// Serverpod still runs the calls itself. Does nothing when DOD doesn't run
  /// the app.
  void wakeForFutureCalls({String job = 'future-calls'}) {
    if (!CronJobs.scheduled) return;
    final off = switch (config) {
      _ when !config.futureCall.enabled || !config.futureCallExecutionEnabled => 'future calls are turned off',
      _ when config.database == null => 'the app has no database',
      _ when config.role.name != 'monolith' => 'the server\'s role is ${config.role.name}, which runs none',
      _ => null,
    };
    if (off != null) {
      stderr.writeln('dod_serverpod: not waking for future calls: $off');
      return;
    }
    final watch = FutureCallWatch(
      _Table(this),
      (time) => CronJobs.runAt(job, time),
      // Two scans that take nothing up, and time for the second to do so.
      patience: config.futureCall.scanInterval * 2 + const Duration(seconds: 5),
    );
    CronJobs.on(job, (_) => watch.run());
    watch.start();
  }
}

/// Serverpod's own tables.
class _Table implements FutureCallTable {
  _Table(this._pod);

  final Serverpod _pod;

  /// Serverpod renews a running call's claim every minute, and takes one that
  /// is 3 minutes old for a dead server's.
  static const _claimLasts = Duration(minutes: 3);

  Future<T> _with<T>(Future<T> Function(Session session) work) => _pod.withSession(work, enableLogging: false);

  @override
  Future<DateTime?> nextAfter(DateTime time) => _with((session) async {
        final next = await FutureCallEntry.db.findFirstRow(session, where: (t) => t.time > time, orderBy: (t) => t.time);
        return next?.time;
      });

  @override
  Future<(int, int)> dueBy(DateTime time) => _with((session) async {
        final due = await FutureCallEntry.db.count(session, where: (t) => t.time <= time);
        if (due == 0) return (0, 0);
        final alive = DateTime.now().toUtc().subtract(_claimLasts);
        return (due, await FutureCallClaimEntry.db.count(session, where: (t) => t.lastHeartbeatTime > alive));
      });
}
