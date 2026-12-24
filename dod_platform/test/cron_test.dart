import 'dart:async';

import 'package:dod_platform/dod_platform.dart';
import 'package:test/test.dart';

void main() {
  test('trigger runs the handler and waits for all of its work', () async {
    final seen = <Object>[];
    CronJobs.on('report', (run) async {
      seen.add((run.name, run.scheduledTime, run.attempt));
      run.waitUntil(Future.delayed(const Duration(milliseconds: 20), () => seen.add('later')));
      await Future<void>.delayed(const Duration(milliseconds: 5));
      seen.add('done');
    });
    final at = DateTime.utc(2030, 1, 2, 3);
    await CronJobs.trigger('report', scheduledTime: at, attempt: 2);
    expect(seen, [('report', at, 2), 'done', 'later']);
  });

  test('a run fails with what its handler, or work it started, throws', () async {
    CronJobs.on('sync', (_) => throw StateError('sync'));
    await expectLater(CronJobs.trigger('sync'), throwsStateError);
    CronJobs.on('late', (run) => run.waitUntil(Future.delayed(const Duration(milliseconds: 5), () => throw StateError('late'))));
    await expectLater(CronJobs.trigger('late'), throwsStateError);
    // Nobody awaits it: it must not stop the process.
    CronJobs.on('stray', (_) async {
      unawaited(Future(() => throw StateError('stray')));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await expectLater(CronJobs.trigger('stray'), throwsStateError);
  });

  test('one run at a time, and only known jobs', () async {
    final gate = Completer<void>();
    CronJobs.on('slow', (_) => gate.future);
    final first = CronJobs.trigger('slow');
    expect(() => CronJobs.trigger('slow'), throwsStateError);
    gate.complete();
    await first;
    await CronJobs.trigger('slow');
    expect(() => CronJobs.trigger('unknown'), throwsStateError);
  });
}
