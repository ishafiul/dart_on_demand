// GENERATED CODE - DO NOT MODIFY BY HAND

part of 'todo_dtos.dart';

// **************************************************************************
// RpcDtoFieldRefGenerator
// **************************************************************************

abstract final class CreateTodoDtoFields {
  static const title = RpcInputField<CreateTodoDto>('title');
}

abstract final class TodoIdDtoFields {
  static const id = RpcInputField<TodoIdDto>('id');
}

abstract final class UpdateTodoDtoFields {
  static const done = RpcInputField<UpdateTodoDto>('done');
  static const id = RpcInputField<UpdateTodoDto>('id');
  static const title = RpcInputField<UpdateTodoDto>('title');
}

abstract final class TodoDtoFields {
  static const done = RpcInputField<TodoDto>('done');
  static const id = RpcInputField<TodoDto>('id');
  static const title = RpcInputField<TodoDto>('title');
}

abstract final class TodoListDtoFields {
  static const items = RpcInputField<TodoListDto>('items');
}

// **************************************************************************
// JsonSerializableGenerator
// **************************************************************************

_CreateTodoDto _$CreateTodoDtoFromJson(Map<String, dynamic> json) =>
    _CreateTodoDto(title: json['title'] as String);

Map<String, dynamic> _$CreateTodoDtoToJson(_CreateTodoDto instance) =>
    <String, dynamic>{'title': instance.title};

_TodoIdDto _$TodoIdDtoFromJson(Map<String, dynamic> json) =>
    _TodoIdDto(id: json['id'] as String);

Map<String, dynamic> _$TodoIdDtoToJson(_TodoIdDto instance) =>
    <String, dynamic>{'id': instance.id};

_UpdateTodoDto _$UpdateTodoDtoFromJson(Map<String, dynamic> json) =>
    _UpdateTodoDto(
      id: json['id'] as String,
      title: json['title'] as String?,
      done: json['done'] as bool?,
    );

Map<String, dynamic> _$UpdateTodoDtoToJson(_UpdateTodoDto instance) =>
    <String, dynamic>{
      'id': instance.id,
      'title': instance.title,
      'done': instance.done,
    };

_TodoDto _$TodoDtoFromJson(Map<String, dynamic> json) => _TodoDto(
  id: json['id'] as String,
  title: json['title'] as String,
  done: json['done'] as bool,
);

Map<String, dynamic> _$TodoDtoToJson(_TodoDto instance) => <String, dynamic>{
  'id': instance.id,
  'title': instance.title,
  'done': instance.done,
};

_TodoListDto _$TodoListDtoFromJson(Map<String, dynamic> json) => _TodoListDto(
  items: (json['items'] as List<dynamic>)
      .map((e) => TodoDto.fromJson(e as Map<String, dynamic>))
      .toList(),
);

Map<String, dynamic> _$TodoListDtoToJson(_TodoListDto instance) =>
    <String, dynamic>{'items': instance.items};

// **************************************************************************
// LuthorGenerator
// **************************************************************************

// ignore: constant_identifier_names
const CreateTodoDtoSchemaKeys = (title: "title");

final SchemaValidator $CreateTodoDtoSchema = l
    .schema({
      CreateTodoDtoSchemaKeys.title: l.string().min(1).max(200).required(),
    })
    .strict()
    .withName("CreateTodoDto");

ValidationResult<CreateTodoDto> $CreateTodoDtoValidate(Object? json) =>
    $CreateTodoDtoSchema.validateSchema(json, fromJson: CreateTodoDto.fromJson);

extension CreateTodoDtoValidationExtension on CreateTodoDto {
  ValidationResult<CreateTodoDto> validateSelf() =>
      $CreateTodoDtoValidate(_$luthorJsonMap(toJson()));
}

// ignore: constant_identifier_names
const CreateTodoDtoErrorKeys = (title: "title");

// ignore: constant_identifier_names
const TodoIdDtoSchemaKeys = (id: "id");

final SchemaValidator $TodoIdDtoSchema = l
    .schema({TodoIdDtoSchemaKeys.id: l.string().required()})
    .withName("TodoIdDto");

ValidationResult<TodoIdDto> $TodoIdDtoValidate(Object? json) =>
    $TodoIdDtoSchema.validateSchema(json, fromJson: TodoIdDto.fromJson);

extension TodoIdDtoValidationExtension on TodoIdDto {
  ValidationResult<TodoIdDto> validateSelf() =>
      $TodoIdDtoValidate(_$luthorJsonMap(toJson()));
}

// ignore: constant_identifier_names
const TodoIdDtoErrorKeys = (id: "id");

// ignore: constant_identifier_names
const UpdateTodoDtoSchemaKeys = (id: "id", title: "title", done: "done");

final SchemaValidator $UpdateTodoDtoSchema = l
    .schema({
      UpdateTodoDtoSchemaKeys.id: l.string().required(),
      UpdateTodoDtoSchemaKeys.title: l.string().min(1).max(200),
      UpdateTodoDtoSchemaKeys.done: l.bool(),
    })
    .withName("UpdateTodoDto");

ValidationResult<UpdateTodoDto> $UpdateTodoDtoValidate(Object? json) =>
    $UpdateTodoDtoSchema.validateSchema(json, fromJson: UpdateTodoDto.fromJson);

extension UpdateTodoDtoValidationExtension on UpdateTodoDto {
  ValidationResult<UpdateTodoDto> validateSelf() =>
      $UpdateTodoDtoValidate(_$luthorJsonMap(toJson()));
}

// ignore: constant_identifier_names
const UpdateTodoDtoErrorKeys = (id: "id", title: "title", done: "done");

// ignore: constant_identifier_names
const TodoDtoSchemaKeys = (id: "id", title: "title", done: "done");

final SchemaValidator $TodoDtoSchema = l
    .schema({
      TodoDtoSchemaKeys.id: l.string().required(),
      TodoDtoSchemaKeys.title: l.string().required(),
      TodoDtoSchemaKeys.done: l.bool().required(),
    })
    .withName("TodoDto");

ValidationResult<TodoDto> $TodoDtoValidate(Object? json) =>
    $TodoDtoSchema.validateSchema(json, fromJson: TodoDto.fromJson);

extension TodoDtoValidationExtension on TodoDto {
  ValidationResult<TodoDto> validateSelf() =>
      $TodoDtoValidate(_$luthorJsonMap(toJson()));
}

// ignore: constant_identifier_names
const TodoDtoErrorKeys = (id: "id", title: "title", done: "done");

// ignore: constant_identifier_names
const TodoListDtoSchemaKeys = (items: "items");

final SchemaValidator $TodoListDtoSchema = l
    .schema({
      TodoListDtoSchemaKeys.items: l
          .list(forwardRef(() => $TodoDtoSchema.required()))
          .required(),
    })
    .withName("TodoListDto");

ValidationResult<TodoListDto> $TodoListDtoValidate(Object? json) =>
    $TodoListDtoSchema.validateSchema(json, fromJson: TodoListDto.fromJson);

extension TodoListDtoValidationExtension on TodoListDto {
  ValidationResult<TodoListDto> validateSelf() =>
      $TodoListDtoValidate(_$luthorJsonMap(toJson()));
}

// ignore: constant_identifier_names
const TodoListDtoErrorKeys = (items: "items");

Map<String, Object?> _$luthorJsonMap(Map<Object?, Object?> map) => {
  for (final entry in map.entries)
    entry.key.toString(): _$luthorJsonValue(entry.value),
};

Object? _$luthorJsonValue(Object? value) {
  if (value == null || value is String || value is num || value is bool) {
    return value;
  }
  if (value is Map) return _$luthorJsonMap(value);
  if (value is Iterable) {
    return [for (final item in value) _$luthorJsonValue(item)];
  }
  try {
    // ignore: avoid_dynamic_calls
    return _$luthorJsonValue((value as dynamic).toJson());
    // ignore: avoid_catching_errors
  } on NoSuchMethodError {
    return value;
  }
}
