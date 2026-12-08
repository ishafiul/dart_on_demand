// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'todo_dtos.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;

/// @nodoc
mixin _$CreateTodoDto {

@HasMin(1)@HasMax(200) String get title;
/// Create a copy of CreateTodoDto
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$CreateTodoDtoCopyWith<CreateTodoDto> get copyWith => _$CreateTodoDtoCopyWithImpl<CreateTodoDto>(this as CreateTodoDto, _$identity);

  /// Serializes this CreateTodoDto to a JSON map.
  Map<String, dynamic> toJson();


@override
bool operator ==(Object other) {
  final _this = this as CreateTodoDto;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is CreateTodoDto&&(identical(other.title, _this.title) || other.title == _this.title));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
  final _this = this as CreateTodoDto;
  return Object.hash(runtimeType,_this.title);
}

@override
String toString() {
  final _this = this as CreateTodoDto;
  return 'CreateTodoDto(title: ${_this.title})';
}


}

/// @nodoc
abstract mixin class $CreateTodoDtoCopyWith<$Res>  {
  factory $CreateTodoDtoCopyWith(CreateTodoDto value, $Res Function(CreateTodoDto) _then) = _$CreateTodoDtoCopyWithImpl;
@useResult
$Res call({
@HasMin(1)@HasMax(200) String title
});




}
/// @nodoc
class _$CreateTodoDtoCopyWithImpl<$Res>
    implements $CreateTodoDtoCopyWith<$Res> {
  _$CreateTodoDtoCopyWithImpl(this._self, this._then);

  final CreateTodoDto _self;
  final $Res Function(CreateTodoDto) _then;

/// Create a copy of CreateTodoDto
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? title = null,}) {
  return _then(CreateTodoDto(
title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,
  ));
}

}


/// Adds pattern-matching-related methods to [CreateTodoDto].
extension CreateTodoDtoPatterns on CreateTodoDto {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _CreateTodoDto value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _CreateTodoDto() when $default != null:
return $default(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _CreateTodoDto value)  $default,){
final _that = this;
switch (_that) {
case _CreateTodoDto():
return $default(_that);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _CreateTodoDto value)?  $default,){
final _that = this;
switch (_that) {
case _CreateTodoDto() when $default != null:
return $default(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function(@HasMin(1)@HasMax(200)  String title)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _CreateTodoDto() when $default != null:
return $default(_that.title);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function(@HasMin(1)@HasMax(200)  String title)  $default,) {final _that = this;
switch (_that) {
case _CreateTodoDto():
return $default(_that.title);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function(@HasMin(1)@HasMax(200)  String title)?  $default,) {final _that = this;
switch (_that) {
case _CreateTodoDto() when $default != null:
return $default(_that.title);case _:
  return null;

}
}

}

/// @nodoc
@JsonSerializable()

class _CreateTodoDto implements CreateTodoDto {
  const _CreateTodoDto({@HasMin(1)@HasMax(200) required this.title});
  factory _CreateTodoDto.fromJson(Map<String, dynamic> json) => _$CreateTodoDtoFromJson(json);

@override@HasMin(1)@HasMax(200) final  String title;

/// Create a copy of CreateTodoDto
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$CreateTodoDtoCopyWith<_CreateTodoDto> get copyWith => __$CreateTodoDtoCopyWithImpl<_CreateTodoDto>(this, _$identity);

@override
Map<String, dynamic> toJson() {
  return _$CreateTodoDtoToJson(this, );
}

@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _CreateTodoDto&&(identical(other.title, title) || other.title == title));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
    return Object.hash(runtimeType,title);
}

@override
String toString() {
    return 'CreateTodoDto(title: $title)';
}


}

/// @nodoc
abstract mixin class _$CreateTodoDtoCopyWith<$Res> implements $CreateTodoDtoCopyWith<$Res> {
  factory _$CreateTodoDtoCopyWith(_CreateTodoDto value, $Res Function(_CreateTodoDto) _then) = __$CreateTodoDtoCopyWithImpl;
@override @useResult
$Res call({
@HasMin(1)@HasMax(200) String title
});




}
/// @nodoc
class __$CreateTodoDtoCopyWithImpl<$Res>
    implements _$CreateTodoDtoCopyWith<$Res> {
  __$CreateTodoDtoCopyWithImpl(this._self, this._then);

  final _CreateTodoDto _self;
  final $Res Function(_CreateTodoDto) _then;

/// Create a copy of CreateTodoDto
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? title = null,}) {
  return _then(_CreateTodoDto(
title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}


/// @nodoc
mixin _$TodoIdDto {

@FromPath() String get id;
/// Create a copy of TodoIdDto
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$TodoIdDtoCopyWith<TodoIdDto> get copyWith => _$TodoIdDtoCopyWithImpl<TodoIdDto>(this as TodoIdDto, _$identity);

  /// Serializes this TodoIdDto to a JSON map.
  Map<String, dynamic> toJson();


@override
bool operator ==(Object other) {
  final _this = this as TodoIdDto;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is TodoIdDto&&(identical(other.id, _this.id) || other.id == _this.id));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
  final _this = this as TodoIdDto;
  return Object.hash(runtimeType,_this.id);
}

@override
String toString() {
  final _this = this as TodoIdDto;
  return 'TodoIdDto(id: ${_this.id})';
}


}

/// @nodoc
abstract mixin class $TodoIdDtoCopyWith<$Res>  {
  factory $TodoIdDtoCopyWith(TodoIdDto value, $Res Function(TodoIdDto) _then) = _$TodoIdDtoCopyWithImpl;
@useResult
$Res call({
@FromPath() String id
});




}
/// @nodoc
class _$TodoIdDtoCopyWithImpl<$Res>
    implements $TodoIdDtoCopyWith<$Res> {
  _$TodoIdDtoCopyWithImpl(this._self, this._then);

  final TodoIdDto _self;
  final $Res Function(TodoIdDto) _then;

/// Create a copy of TodoIdDto
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? id = null,}) {
  return _then(TodoIdDto(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,
  ));
}

}


/// Adds pattern-matching-related methods to [TodoIdDto].
extension TodoIdDtoPatterns on TodoIdDto {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _TodoIdDto value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _TodoIdDto() when $default != null:
return $default(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _TodoIdDto value)  $default,){
final _that = this;
switch (_that) {
case _TodoIdDto():
return $default(_that);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _TodoIdDto value)?  $default,){
final _that = this;
switch (_that) {
case _TodoIdDto() when $default != null:
return $default(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function(@FromPath()  String id)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _TodoIdDto() when $default != null:
return $default(_that.id);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function(@FromPath()  String id)  $default,) {final _that = this;
switch (_that) {
case _TodoIdDto():
return $default(_that.id);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function(@FromPath()  String id)?  $default,) {final _that = this;
switch (_that) {
case _TodoIdDto() when $default != null:
return $default(_that.id);case _:
  return null;

}
}

}

/// @nodoc
@JsonSerializable()

class _TodoIdDto implements TodoIdDto {
  const _TodoIdDto({@FromPath() required this.id});
  factory _TodoIdDto.fromJson(Map<String, dynamic> json) => _$TodoIdDtoFromJson(json);

@override@FromPath() final  String id;

/// Create a copy of TodoIdDto
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$TodoIdDtoCopyWith<_TodoIdDto> get copyWith => __$TodoIdDtoCopyWithImpl<_TodoIdDto>(this, _$identity);

@override
Map<String, dynamic> toJson() {
  return _$TodoIdDtoToJson(this, );
}

@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _TodoIdDto&&(identical(other.id, id) || other.id == id));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
    return Object.hash(runtimeType,id);
}

@override
String toString() {
    return 'TodoIdDto(id: $id)';
}


}

/// @nodoc
abstract mixin class _$TodoIdDtoCopyWith<$Res> implements $TodoIdDtoCopyWith<$Res> {
  factory _$TodoIdDtoCopyWith(_TodoIdDto value, $Res Function(_TodoIdDto) _then) = __$TodoIdDtoCopyWithImpl;
@override @useResult
$Res call({
@FromPath() String id
});




}
/// @nodoc
class __$TodoIdDtoCopyWithImpl<$Res>
    implements _$TodoIdDtoCopyWith<$Res> {
  __$TodoIdDtoCopyWithImpl(this._self, this._then);

  final _TodoIdDto _self;
  final $Res Function(_TodoIdDto) _then;

/// Create a copy of TodoIdDto
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,}) {
  return _then(_TodoIdDto(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}


/// @nodoc
mixin _$UpdateTodoDto {

@FromPath() String get id;@HasMin(1)@HasMax(200) String? get title; bool? get done;
/// Create a copy of UpdateTodoDto
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$UpdateTodoDtoCopyWith<UpdateTodoDto> get copyWith => _$UpdateTodoDtoCopyWithImpl<UpdateTodoDto>(this as UpdateTodoDto, _$identity);

  /// Serializes this UpdateTodoDto to a JSON map.
  Map<String, dynamic> toJson();


@override
bool operator ==(Object other) {
  final _this = this as UpdateTodoDto;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is UpdateTodoDto&&(identical(other.id, _this.id) || other.id == _this.id)&&(identical(other.title, _this.title) || other.title == _this.title)&&(identical(other.done, _this.done) || other.done == _this.done));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
  final _this = this as UpdateTodoDto;
  return Object.hash(runtimeType,_this.id,_this.title,_this.done);
}

@override
String toString() {
  final _this = this as UpdateTodoDto;
  return 'UpdateTodoDto(id: ${_this.id}, title: ${_this.title}, done: ${_this.done})';
}


}

/// @nodoc
abstract mixin class $UpdateTodoDtoCopyWith<$Res>  {
  factory $UpdateTodoDtoCopyWith(UpdateTodoDto value, $Res Function(UpdateTodoDto) _then) = _$UpdateTodoDtoCopyWithImpl;
@useResult
$Res call({
@FromPath() String id,@HasMin(1)@HasMax(200) String? title, bool? done
});




}
/// @nodoc
class _$UpdateTodoDtoCopyWithImpl<$Res>
    implements $UpdateTodoDtoCopyWith<$Res> {
  _$UpdateTodoDtoCopyWithImpl(this._self, this._then);

  final UpdateTodoDto _self;
  final $Res Function(UpdateTodoDto) _then;

/// Create a copy of UpdateTodoDto
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? id = null,Object? title = freezed,Object? done = freezed,}) {
  return _then(UpdateTodoDto(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,title: freezed == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String?,done: freezed == done ? _self.done : done // ignore: cast_nullable_to_non_nullable
as bool?,
  ));
}

}


/// Adds pattern-matching-related methods to [UpdateTodoDto].
extension UpdateTodoDtoPatterns on UpdateTodoDto {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _UpdateTodoDto value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _UpdateTodoDto() when $default != null:
return $default(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _UpdateTodoDto value)  $default,){
final _that = this;
switch (_that) {
case _UpdateTodoDto():
return $default(_that);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _UpdateTodoDto value)?  $default,){
final _that = this;
switch (_that) {
case _UpdateTodoDto() when $default != null:
return $default(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function(@FromPath()  String id, @HasMin(1)@HasMax(200)  String? title,  bool? done)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _UpdateTodoDto() when $default != null:
return $default(_that.id,_that.title,_that.done);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function(@FromPath()  String id, @HasMin(1)@HasMax(200)  String? title,  bool? done)  $default,) {final _that = this;
switch (_that) {
case _UpdateTodoDto():
return $default(_that.id,_that.title,_that.done);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function(@FromPath()  String id, @HasMin(1)@HasMax(200)  String? title,  bool? done)?  $default,) {final _that = this;
switch (_that) {
case _UpdateTodoDto() when $default != null:
return $default(_that.id,_that.title,_that.done);case _:
  return null;

}
}

}

/// @nodoc
@JsonSerializable()

class _UpdateTodoDto implements UpdateTodoDto {
  const _UpdateTodoDto({@FromPath() required this.id, @HasMin(1)@HasMax(200) this.title, this.done});
  factory _UpdateTodoDto.fromJson(Map<String, dynamic> json) => _$UpdateTodoDtoFromJson(json);

@override@FromPath() final  String id;
@override@HasMin(1)@HasMax(200) final  String? title;
@override final  bool? done;

/// Create a copy of UpdateTodoDto
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$UpdateTodoDtoCopyWith<_UpdateTodoDto> get copyWith => __$UpdateTodoDtoCopyWithImpl<_UpdateTodoDto>(this, _$identity);

@override
Map<String, dynamic> toJson() {
  return _$UpdateTodoDtoToJson(this, );
}

@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _UpdateTodoDto&&(identical(other.id, id) || other.id == id)&&(identical(other.title, title) || other.title == title)&&(identical(other.done, done) || other.done == done));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
    return Object.hash(runtimeType,id,title,done);
}

@override
String toString() {
    return 'UpdateTodoDto(id: $id, title: $title, done: $done)';
}


}

/// @nodoc
abstract mixin class _$UpdateTodoDtoCopyWith<$Res> implements $UpdateTodoDtoCopyWith<$Res> {
  factory _$UpdateTodoDtoCopyWith(_UpdateTodoDto value, $Res Function(_UpdateTodoDto) _then) = __$UpdateTodoDtoCopyWithImpl;
@override @useResult
$Res call({
@FromPath() String id,@HasMin(1)@HasMax(200) String? title, bool? done
});




}
/// @nodoc
class __$UpdateTodoDtoCopyWithImpl<$Res>
    implements _$UpdateTodoDtoCopyWith<$Res> {
  __$UpdateTodoDtoCopyWithImpl(this._self, this._then);

  final _UpdateTodoDto _self;
  final $Res Function(_UpdateTodoDto) _then;

/// Create a copy of UpdateTodoDto
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? title = freezed,Object? done = freezed,}) {
  return _then(_UpdateTodoDto(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,title: freezed == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String?,done: freezed == done ? _self.done : done // ignore: cast_nullable_to_non_nullable
as bool?,
  ));
}


}


/// @nodoc
mixin _$TodoDto {

 String get id; String get title; bool get done;
/// Create a copy of TodoDto
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$TodoDtoCopyWith<TodoDto> get copyWith => _$TodoDtoCopyWithImpl<TodoDto>(this as TodoDto, _$identity);

  /// Serializes this TodoDto to a JSON map.
  Map<String, dynamic> toJson();


@override
bool operator ==(Object other) {
  final _this = this as TodoDto;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is TodoDto&&(identical(other.id, _this.id) || other.id == _this.id)&&(identical(other.title, _this.title) || other.title == _this.title)&&(identical(other.done, _this.done) || other.done == _this.done));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
  final _this = this as TodoDto;
  return Object.hash(runtimeType,_this.id,_this.title,_this.done);
}

@override
String toString() {
  final _this = this as TodoDto;
  return 'TodoDto(id: ${_this.id}, title: ${_this.title}, done: ${_this.done})';
}


}

/// @nodoc
abstract mixin class $TodoDtoCopyWith<$Res>  {
  factory $TodoDtoCopyWith(TodoDto value, $Res Function(TodoDto) _then) = _$TodoDtoCopyWithImpl;
@useResult
$Res call({
 String id, String title, bool done
});




}
/// @nodoc
class _$TodoDtoCopyWithImpl<$Res>
    implements $TodoDtoCopyWith<$Res> {
  _$TodoDtoCopyWithImpl(this._self, this._then);

  final TodoDto _self;
  final $Res Function(TodoDto) _then;

/// Create a copy of TodoDto
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? id = null,Object? title = null,Object? done = null,}) {
  return _then(TodoDto(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,done: null == done ? _self.done : done // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}

}


/// Adds pattern-matching-related methods to [TodoDto].
extension TodoDtoPatterns on TodoDto {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _TodoDto value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _TodoDto() when $default != null:
return $default(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _TodoDto value)  $default,){
final _that = this;
switch (_that) {
case _TodoDto():
return $default(_that);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _TodoDto value)?  $default,){
final _that = this;
switch (_that) {
case _TodoDto() when $default != null:
return $default(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( String id,  String title,  bool done)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _TodoDto() when $default != null:
return $default(_that.id,_that.title,_that.done);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( String id,  String title,  bool done)  $default,) {final _that = this;
switch (_that) {
case _TodoDto():
return $default(_that.id,_that.title,_that.done);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( String id,  String title,  bool done)?  $default,) {final _that = this;
switch (_that) {
case _TodoDto() when $default != null:
return $default(_that.id,_that.title,_that.done);case _:
  return null;

}
}

}

/// @nodoc
@JsonSerializable()

class _TodoDto implements TodoDto {
  const _TodoDto({required this.id, required this.title, required this.done});
  factory _TodoDto.fromJson(Map<String, dynamic> json) => _$TodoDtoFromJson(json);

@override final  String id;
@override final  String title;
@override final  bool done;

/// Create a copy of TodoDto
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$TodoDtoCopyWith<_TodoDto> get copyWith => __$TodoDtoCopyWithImpl<_TodoDto>(this, _$identity);

@override
Map<String, dynamic> toJson() {
  return _$TodoDtoToJson(this, );
}

@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _TodoDto&&(identical(other.id, id) || other.id == id)&&(identical(other.title, title) || other.title == title)&&(identical(other.done, done) || other.done == done));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
    return Object.hash(runtimeType,id,title,done);
}

@override
String toString() {
    return 'TodoDto(id: $id, title: $title, done: $done)';
}


}

/// @nodoc
abstract mixin class _$TodoDtoCopyWith<$Res> implements $TodoDtoCopyWith<$Res> {
  factory _$TodoDtoCopyWith(_TodoDto value, $Res Function(_TodoDto) _then) = __$TodoDtoCopyWithImpl;
@override @useResult
$Res call({
 String id, String title, bool done
});




}
/// @nodoc
class __$TodoDtoCopyWithImpl<$Res>
    implements _$TodoDtoCopyWith<$Res> {
  __$TodoDtoCopyWithImpl(this._self, this._then);

  final _TodoDto _self;
  final $Res Function(_TodoDto) _then;

/// Create a copy of TodoDto
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? title = null,Object? done = null,}) {
  return _then(_TodoDto(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,title: null == title ? _self.title : title // ignore: cast_nullable_to_non_nullable
as String,done: null == done ? _self.done : done // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}


/// @nodoc
mixin _$TodoListDto {

 List<TodoDto> get items;
/// Create a copy of TodoListDto
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$TodoListDtoCopyWith<TodoListDto> get copyWith => _$TodoListDtoCopyWithImpl<TodoListDto>(this as TodoListDto, _$identity);

  /// Serializes this TodoListDto to a JSON map.
  Map<String, dynamic> toJson();


@override
bool operator ==(Object other) {
  final _this = this as TodoListDto;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is TodoListDto&&const DeepCollectionEquality().equals(other.items, _this.items));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
  final _this = this as TodoListDto;
  return Object.hash(runtimeType,const DeepCollectionEquality().hash(_this.items));
}

@override
String toString() {
  final _this = this as TodoListDto;
  return 'TodoListDto(items: ${_this.items})';
}


}

/// @nodoc
abstract mixin class $TodoListDtoCopyWith<$Res>  {
  factory $TodoListDtoCopyWith(TodoListDto value, $Res Function(TodoListDto) _then) = _$TodoListDtoCopyWithImpl;
@useResult
$Res call({
 List<TodoDto> items
});




}
/// @nodoc
class _$TodoListDtoCopyWithImpl<$Res>
    implements $TodoListDtoCopyWith<$Res> {
  _$TodoListDtoCopyWithImpl(this._self, this._then);

  final TodoListDto _self;
  final $Res Function(TodoListDto) _then;

/// Create a copy of TodoListDto
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? items = null,}) {
  return _then(TodoListDto(
items: null == items ? _self.items : items // ignore: cast_nullable_to_non_nullable
as List<TodoDto>,
  ));
}

}


/// Adds pattern-matching-related methods to [TodoListDto].
extension TodoListDtoPatterns on TodoListDto {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _TodoListDto value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _TodoListDto() when $default != null:
return $default(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _TodoListDto value)  $default,){
final _that = this;
switch (_that) {
case _TodoListDto():
return $default(_that);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _TodoListDto value)?  $default,){
final _that = this;
switch (_that) {
case _TodoListDto() when $default != null:
return $default(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( List<TodoDto> items)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _TodoListDto() when $default != null:
return $default(_that.items);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( List<TodoDto> items)  $default,) {final _that = this;
switch (_that) {
case _TodoListDto():
return $default(_that.items);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( List<TodoDto> items)?  $default,) {final _that = this;
switch (_that) {
case _TodoListDto() when $default != null:
return $default(_that.items);case _:
  return null;

}
}

}

/// @nodoc
@JsonSerializable()

class _TodoListDto implements TodoListDto {
  const _TodoListDto({required  List<TodoDto> items}): _items = items;
  factory _TodoListDto.fromJson(Map<String, dynamic> json) => _$TodoListDtoFromJson(json);

 final  List<TodoDto> _items;
@override List<TodoDto> get items {
  if (_items is EqualUnmodifiableListView) return _items;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_items);
}


/// Create a copy of TodoListDto
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$TodoListDtoCopyWith<_TodoListDto> get copyWith => __$TodoListDtoCopyWithImpl<_TodoListDto>(this, _$identity);

@override
Map<String, dynamic> toJson() {
  return _$TodoListDtoToJson(this, );
}

@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _TodoListDto&&const DeepCollectionEquality().equals(other.items, _items));
}

@JsonKey(includeFromJson: false, includeToJson: false)
@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_items));
}

@override
String toString() {
    return 'TodoListDto(items: $items)';
}


}

/// @nodoc
abstract mixin class _$TodoListDtoCopyWith<$Res> implements $TodoListDtoCopyWith<$Res> {
  factory _$TodoListDtoCopyWith(_TodoListDto value, $Res Function(_TodoListDto) _then) = __$TodoListDtoCopyWithImpl;
@override @useResult
$Res call({
 List<TodoDto> items
});




}
/// @nodoc
class __$TodoListDtoCopyWithImpl<$Res>
    implements _$TodoListDtoCopyWith<$Res> {
  __$TodoListDtoCopyWithImpl(this._self, this._then);

  final _TodoListDto _self;
  final $Res Function(_TodoListDto) _then;

/// Create a copy of TodoListDto
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? items = null,}) {
  return _then(_TodoListDto(
items: null == items ? _self._items : items // ignore: cast_nullable_to_non_nullable
as List<TodoDto>,
  ));
}


}

// dart format on
