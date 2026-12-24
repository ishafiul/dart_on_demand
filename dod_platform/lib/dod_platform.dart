/// Storage, durable objects, cron jobs and queues for apps run on DOD, reached on the app's private platform
/// socket (`DOD_PLATFORM_SOCKET`). Plain `dart:io`: works with shelf, Relic,
/// Dart Frog, Serverpod or no framework at all.
///
/// Run anywhere else (`dart run` on a laptop, tests), it keeps data in
/// memory instead, so the same code works locally.
///
/// ```dart
/// final cache = Kv('CACHE'); // [[kv]] binding = "CACHE" in app.toml
/// await cache.put('user:1', 'Ada', ttl: const Duration(minutes: 10));
/// print(await cache.get('user:1'));
/// ```
library;

export 'src/cron.dart' show CronException, CronHandler, CronJobs, CronRun;
export 'src/kv.dart' show Kv, KvException, KvKey, KvPage;
export 'src/objects.dart'
    show
        AlarmInfo,
        DurableObject,
        DurableObjectException,
        DurableObjectFactory,
        DurableObjectNamespace,
        DurableObjectState,
        DurableObjectStorage,
        DurableObjectStub,
        DurableObjects,
        HibernatableWebSocket,
        ObjectRequest,
        ObjectResponse;
export 'src/queue.dart' show BatchHandler, DeadLetter, MessageHandler, Queue, QueueBatch, QueueException, QueueMessage, Queues;
