import 'package:dart_orpc/dart_orpc.dart';
import 'package:freezed_annotation/freezed_annotation.dart';

part 'todo_dtos.freezed.dart';
part 'todo_dtos.g.dart';

@Luthor(unknownKeys: .strict)
@freezed
abstract class CreateTodoDto with _$CreateTodoDto {
  const factory CreateTodoDto({
    @HasMin(1) @HasMax(200) required String title,
  }) = _CreateTodoDto;

  factory CreateTodoDto.fromJson(Map<String, dynamic> json) =>
      _$CreateTodoDtoFromJson(json);
}

@luthor
@freezed
abstract class TodoIdDto with _$TodoIdDto {
  const factory TodoIdDto({@FromPath() required String id}) = _TodoIdDto;

  factory TodoIdDto.fromJson(Map<String, dynamic> json) =>
      _$TodoIdDtoFromJson(json);
}

@luthor
@freezed
abstract class UpdateTodoDto with _$UpdateTodoDto {
  const factory UpdateTodoDto({
    @FromPath() required String id,
    @HasMin(1) @HasMax(200) String? title,
    bool? done,
  }) = _UpdateTodoDto;

  factory UpdateTodoDto.fromJson(Map<String, dynamic> json) =>
      _$UpdateTodoDtoFromJson(json);
}

@luthor
@freezed
abstract class TodoDto with _$TodoDto {
  const factory TodoDto({
    required String id,
    required String title,
    required bool done,
  }) = _TodoDto;

  factory TodoDto.fromJson(Map<String, dynamic> json) =>
      _$TodoDtoFromJson(json);
}

@luthor
@freezed
abstract class TodoListDto with _$TodoListDto {
  const factory TodoListDto({required List<TodoDto> items}) = _TodoListDto;

  factory TodoListDto.fromJson(Map<String, dynamic> json) =>
      _$TodoListDtoFromJson(json);
}
