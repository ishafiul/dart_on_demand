import 'dart:async';

import 'package:dod_serverpod/src/watch.dart';
import 'package:test/test.dart';

class Table implements FutureCallTable {
  final calls = <DateTime>[];
  int running = 0;

  @override
  Future<DateTime?> nextAfter(DateTime time) async {
    final later = calls.where((c) => c.isAfter(time)).toList()..sort();
    return later.firstOrNull;
  }

  @override
  Future<(int, int)> dueBy(DateTime time) async => (calls.where((c) => !c.isAfter(time)).length, running);
}

void main() {
  late Table table;
  late List<DateTime?> asked;
  late FutureCallWatch watch;
  final now = DateTime.now().toUtc();
  final past = now.subtract(const Duration(hours: 1)), soon = now.add(const Duration(hours: 1));

  setUp(() {
    table = Table();
    asked = [];
    watch = FutureCallWatch(
      table,
      (t) async => asked.add(t),
      patience: const Duration(milliseconds: 80),
      every: const Duration(milliseconds: 10),
      poll: const Duration(milliseconds: 5),
    );
  });

  test('asks to be woken for the next call, once for each change', () async {
    final timer = watch.start();
    addTearDown(timer.cancel);
    Future<void> looks() => Future.delayed(const Duration(milliseconds: 50));
    await looks();
    table.calls.addAll([soon.add(const Duration(hours: 1)), past, soon]);
    await looks();
    table.calls.clear();
    await looks();
    expect(asked, [null, soon, null]);
  });

  test('a run lasts until its calls are done, however long they take', () async {
    table
      ..calls.addAll([past, soon])
      ..running = 1;
    var done = false;
    final run = watch.run().then((_) => done = true);
    await Future<void>.delayed(const Duration(milliseconds: 200));
    expect(done, isFalse);
    table
      ..calls.remove(past)
      ..running = 0;
    await run;
    expect(asked, [soon]);
  });

  test('a run gives up on calls nothing takes up, and does not wake for them', () async {
    table.calls.add(past);
    await watch.run();
    expect(asked, [null]);
  });

  test('after a failed request it asks again', () async {
    var fail = true;
    watch = FutureCallWatch(table, (t) async => fail ? throw StateError('no') : asked.add(t), patience: Duration.zero);
    table.calls.add(soon);
    await expectLater(watch.tell(now), throwsStateError);
    fail = false;
    await watch.tell(now);
    expect(asked, [soon]);
  });
}
