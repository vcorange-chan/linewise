// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'events.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$AppEvent {

 BigInt get seq; String get payload;
/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEventCopyWith<AppEvent> get copyWith => _$AppEventCopyWithImpl<AppEvent>(this as AppEvent, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent&&(identical(other.seq, seq) || other.seq == seq)&&(identical(other.payload, payload) || other.payload == payload));
}


@override
int get hashCode => Object.hash(runtimeType,seq,payload);

@override
String toString() {
  return 'AppEvent(seq: $seq, payload: $payload)';
}


}

/// @nodoc
abstract mixin class $AppEventCopyWith<$Res>  {
  factory $AppEventCopyWith(AppEvent value, $Res Function(AppEvent) _then) = _$AppEventCopyWithImpl;
@useResult
$Res call({
 BigInt seq, String payload
});




}
/// @nodoc
class _$AppEventCopyWithImpl<$Res>
    implements $AppEventCopyWith<$Res> {
  _$AppEventCopyWithImpl(this._self, this._then);

  final AppEvent _self;
  final $Res Function(AppEvent) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? seq = null,Object? payload = null,}) {
  return _then(_self.copyWith(
seq: null == seq ? _self.seq : seq // ignore: cast_nullable_to_non_nullable
as BigInt,payload: null == payload ? _self.payload : payload // ignore: cast_nullable_to_non_nullable
as String,
  ));
}

}


/// Adds pattern-matching-related methods to [AppEvent].
extension AppEventPatterns on AppEvent {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( AppEvent_Echo value)?  echo,required TResult orElse(),}){
final _that = this;
switch (_that) {
case AppEvent_Echo() when echo != null:
return echo(_that);case _:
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

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( AppEvent_Echo value)  echo,}){
final _that = this;
switch (_that) {
case AppEvent_Echo():
return echo(_that);}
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( AppEvent_Echo value)?  echo,}){
final _that = this;
switch (_that) {
case AppEvent_Echo() when echo != null:
return echo(_that);case _:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( BigInt seq,  String payload)?  echo,required TResult orElse(),}) {final _that = this;
switch (_that) {
case AppEvent_Echo() when echo != null:
return echo(_that.seq,_that.payload);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( BigInt seq,  String payload)  echo,}) {final _that = this;
switch (_that) {
case AppEvent_Echo():
return echo(_that.seq,_that.payload);}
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( BigInt seq,  String payload)?  echo,}) {final _that = this;
switch (_that) {
case AppEvent_Echo() when echo != null:
return echo(_that.seq,_that.payload);case _:
  return null;

}
}

}

/// @nodoc


class AppEvent_Echo extends AppEvent {
  const AppEvent_Echo({required this.seq, required this.payload}): super._();
  

@override final  BigInt seq;
@override final  String payload;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppEvent_EchoCopyWith<AppEvent_Echo> get copyWith => _$AppEvent_EchoCopyWithImpl<AppEvent_Echo>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AppEvent_Echo&&(identical(other.seq, seq) || other.seq == seq)&&(identical(other.payload, payload) || other.payload == payload));
}


@override
int get hashCode => Object.hash(runtimeType,seq,payload);

@override
String toString() {
  return 'AppEvent.echo(seq: $seq, payload: $payload)';
}


}

/// @nodoc
abstract mixin class $AppEvent_EchoCopyWith<$Res> implements $AppEventCopyWith<$Res> {
  factory $AppEvent_EchoCopyWith(AppEvent_Echo value, $Res Function(AppEvent_Echo) _then) = _$AppEvent_EchoCopyWithImpl;
@override @useResult
$Res call({
 BigInt seq, String payload
});




}
/// @nodoc
class _$AppEvent_EchoCopyWithImpl<$Res>
    implements $AppEvent_EchoCopyWith<$Res> {
  _$AppEvent_EchoCopyWithImpl(this._self, this._then);

  final AppEvent_Echo _self;
  final $Res Function(AppEvent_Echo) _then;

/// Create a copy of AppEvent
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? seq = null,Object? payload = null,}) {
  return _then(AppEvent_Echo(
seq: null == seq ? _self.seq : seq // ignore: cast_nullable_to_non_nullable
as BigInt,payload: null == payload ? _self.payload : payload // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

// dart format on
