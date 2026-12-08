import 'package:dart_orpc/dart_orpc.dart';

import 'todo_controller.dart';
import 'todo_service.dart';

@Module(controllers: [TodoController], providers: [TodoService])
final class TodoModule {
  const TodoModule();
}
