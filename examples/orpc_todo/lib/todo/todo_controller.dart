import 'package:dart_orpc/dart_orpc.dart';

import 'todo_dtos.dart';
import 'todo_service.dart';

@Controller('todo')
final class TodoController {
  TodoController(this.service);
  final TodoService service;

  @RpcMethod(
    name: 'list',
    path: RestMapping.get('/todos'),
    description: 'List every todo.',
    tags: ['todo'],
  )
  Future<TodoListDto> list(RpcContext _) => service.list();

  @RpcMethod(
    name: 'create',
    path: RestMapping.post('/todos', statusCode: 201),
    description: 'Create a todo with a title of 1 to 200 characters.',
    tags: ['todo'],
  )
  Future<TodoDto> create(RpcContext _, @RpcInput() CreateTodoDto input) =>
      service.create(input.title);

  @RpcMethod(
    name: 'get',
    path: RestMapping.get('/todos/:id'),
    description: 'Find a todo by its id.',
    tags: ['todo'],
  )
  Future<TodoDto> get(RpcContext _, @RpcInput() TodoIdDto input) =>
      service.get(input.id);

  @RpcMethod(
    name: 'update',
    path: RestMapping.patch('/todos/:id'),
    description: 'Change a todo\'s title, or mark it done.',
    tags: ['todo'],
  )
  Future<TodoDto> update(RpcContext _, @RpcInput() UpdateTodoDto input) =>
      service.update(input.id, title: input.title, done: input.done);

  @RpcMethod(
    name: 'delete',
    path: RestMapping.delete('/todos/:id'),
    description: 'Delete a todo and return it.',
    tags: ['todo'],
  )
  Future<TodoDto> delete(RpcContext _, @RpcInput() TodoIdDto input) =>
      service.delete(input.id);
}
