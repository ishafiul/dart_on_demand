import 'dart:math';

import 'package:dart_orpc/dart_orpc.dart';
import 'package:dod_platform/dod_platform.dart';

import 'todo_dtos.dart';

/// Keeps todos in the node's key-value store, not in memory: the runtime
/// stops an idle app, and a busy one can run as several copies. Run alone,
/// dod_platform keeps them in memory.
@Service()
final class TodoService {
  final Kv _kv = Kv('TODOS');
  final Random _random = Random.secure();

  Future<TodoListDto> list() async {
    final items = <TodoDto>[];
    await for (final key in _kv.keys()) {
      final todo = await _read(key.name);
      if (todo != null) items.add(todo);
    }
    return TodoListDto(items: items);
  }

  Future<TodoDto> create(String title) async {
    final todo = TodoDto(id: _newId(), title: title, done: false);
    await _kv.putJson(todo.id, todo.toJson());
    return todo;
  }

  Future<TodoDto> get(String id) async =>
      await _read(id) ?? (throw RpcException.notFound('No todo $id.'));

  Future<TodoDto> update(String id, {String? title, bool? done}) async {
    final old = await get(id);
    final todo = old.copyWith(title: title ?? old.title, done: done ?? old.done);
    await _kv.putJson(id, todo.toJson());
    return todo;
  }

  Future<TodoDto> delete(String id) async {
    final todo = await get(id);
    await _kv.delete(id);
    return todo;
  }

  Future<TodoDto?> _read(String id) async {
    final json = await _kv.getJson(id);
    return json == null ? null : TodoDto.fromJson(json as Map<String, dynamic>);
  }

  String _newId() => List.generate(
    8,
    (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
  ).join();
}
