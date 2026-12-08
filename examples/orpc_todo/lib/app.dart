import 'package:dart_orpc/dart_orpc.dart';

import 'todo/todo_module.dart';

@Module(imports: [TodoModule])
final class AppModule {
  const AppModule();
}
