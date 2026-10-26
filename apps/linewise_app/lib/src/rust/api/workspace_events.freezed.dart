// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'workspace_events.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$WorkspaceEventKind {





@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is WorkspaceEventKind);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'WorkspaceEventKind()';
}


}

/// @nodoc
class $WorkspaceEventKindCopyWith<$Res>  {
$WorkspaceEventKindCopyWith(WorkspaceEventKind _, $Res Function(WorkspaceEventKind) __);
}


/// Adds pattern-matching-related methods to [WorkspaceEventKind].
extension WorkspaceEventKindPatterns on WorkspaceEventKind {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( WorkspaceEventKind_ImportStarted value)?  importStarted,TResult Function( WorkspaceEventKind_TaskStageChanged value)?  taskStageChanged,TResult Function( WorkspaceEventKind_MaterialReady value)?  materialReady,TResult Function( WorkspaceEventKind_TextTailDeferred value)?  textTailDeferred,required TResult orElse(),}){
final _that = this;
switch (_that) {
case WorkspaceEventKind_ImportStarted() when importStarted != null:
return importStarted(_that);case WorkspaceEventKind_TaskStageChanged() when taskStageChanged != null:
return taskStageChanged(_that);case WorkspaceEventKind_MaterialReady() when materialReady != null:
return materialReady(_that);case WorkspaceEventKind_TextTailDeferred() when textTailDeferred != null:
return textTailDeferred(_that);case _:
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

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( WorkspaceEventKind_ImportStarted value)  importStarted,required TResult Function( WorkspaceEventKind_TaskStageChanged value)  taskStageChanged,required TResult Function( WorkspaceEventKind_MaterialReady value)  materialReady,required TResult Function( WorkspaceEventKind_TextTailDeferred value)  textTailDeferred,}){
final _that = this;
switch (_that) {
case WorkspaceEventKind_ImportStarted():
return importStarted(_that);case WorkspaceEventKind_TaskStageChanged():
return taskStageChanged(_that);case WorkspaceEventKind_MaterialReady():
return materialReady(_that);case WorkspaceEventKind_TextTailDeferred():
return textTailDeferred(_that);}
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( WorkspaceEventKind_ImportStarted value)?  importStarted,TResult? Function( WorkspaceEventKind_TaskStageChanged value)?  taskStageChanged,TResult? Function( WorkspaceEventKind_MaterialReady value)?  materialReady,TResult? Function( WorkspaceEventKind_TextTailDeferred value)?  textTailDeferred,}){
final _that = this;
switch (_that) {
case WorkspaceEventKind_ImportStarted() when importStarted != null:
return importStarted(_that);case WorkspaceEventKind_TaskStageChanged() when taskStageChanged != null:
return taskStageChanged(_that);case WorkspaceEventKind_MaterialReady() when materialReady != null:
return materialReady(_that);case WorkspaceEventKind_TextTailDeferred() when textTailDeferred != null:
return textTailDeferred(_that);case _:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  importStarted,TResult Function( ProcessingStage stage,  int percent)?  taskStageChanged,TResult Function( String materialId)?  materialReady,TResult Function( String requestFingerprint,  TailCoverageRecovery coverage)?  textTailDeferred,required TResult orElse(),}) {final _that = this;
switch (_that) {
case WorkspaceEventKind_ImportStarted() when importStarted != null:
return importStarted();case WorkspaceEventKind_TaskStageChanged() when taskStageChanged != null:
return taskStageChanged(_that.stage,_that.percent);case WorkspaceEventKind_MaterialReady() when materialReady != null:
return materialReady(_that.materialId);case WorkspaceEventKind_TextTailDeferred() when textTailDeferred != null:
return textTailDeferred(_that.requestFingerprint,_that.coverage);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  importStarted,required TResult Function( ProcessingStage stage,  int percent)  taskStageChanged,required TResult Function( String materialId)  materialReady,required TResult Function( String requestFingerprint,  TailCoverageRecovery coverage)  textTailDeferred,}) {final _that = this;
switch (_that) {
case WorkspaceEventKind_ImportStarted():
return importStarted();case WorkspaceEventKind_TaskStageChanged():
return taskStageChanged(_that.stage,_that.percent);case WorkspaceEventKind_MaterialReady():
return materialReady(_that.materialId);case WorkspaceEventKind_TextTailDeferred():
return textTailDeferred(_that.requestFingerprint,_that.coverage);}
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  importStarted,TResult? Function( ProcessingStage stage,  int percent)?  taskStageChanged,TResult? Function( String materialId)?  materialReady,TResult? Function( String requestFingerprint,  TailCoverageRecovery coverage)?  textTailDeferred,}) {final _that = this;
switch (_that) {
case WorkspaceEventKind_ImportStarted() when importStarted != null:
return importStarted();case WorkspaceEventKind_TaskStageChanged() when taskStageChanged != null:
return taskStageChanged(_that.stage,_that.percent);case WorkspaceEventKind_MaterialReady() when materialReady != null:
return materialReady(_that.materialId);case WorkspaceEventKind_TextTailDeferred() when textTailDeferred != null:
return textTailDeferred(_that.requestFingerprint,_that.coverage);case _:
  return null;

}
}

}

/// @nodoc


class WorkspaceEventKind_ImportStarted extends WorkspaceEventKind {
  const WorkspaceEventKind_ImportStarted(): super._();
  






@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is WorkspaceEventKind_ImportStarted);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
  return 'WorkspaceEventKind.importStarted()';
}


}




/// @nodoc


class WorkspaceEventKind_TaskStageChanged extends WorkspaceEventKind {
  const WorkspaceEventKind_TaskStageChanged({required this.stage, required this.percent}): super._();
  

 final  ProcessingStage stage;
 final  int percent;

/// Create a copy of WorkspaceEventKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$WorkspaceEventKind_TaskStageChangedCopyWith<WorkspaceEventKind_TaskStageChanged> get copyWith => _$WorkspaceEventKind_TaskStageChangedCopyWithImpl<WorkspaceEventKind_TaskStageChanged>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is WorkspaceEventKind_TaskStageChanged&&(identical(other.stage, stage) || other.stage == stage)&&(identical(other.percent, percent) || other.percent == percent));
}


@override
int get hashCode => Object.hash(runtimeType,stage,percent);

@override
String toString() {
  return 'WorkspaceEventKind.taskStageChanged(stage: $stage, percent: $percent)';
}


}

/// @nodoc
abstract mixin class $WorkspaceEventKind_TaskStageChangedCopyWith<$Res> implements $WorkspaceEventKindCopyWith<$Res> {
  factory $WorkspaceEventKind_TaskStageChangedCopyWith(WorkspaceEventKind_TaskStageChanged value, $Res Function(WorkspaceEventKind_TaskStageChanged) _then) = _$WorkspaceEventKind_TaskStageChangedCopyWithImpl;
@useResult
$Res call({
 ProcessingStage stage, int percent
});




}
/// @nodoc
class _$WorkspaceEventKind_TaskStageChangedCopyWithImpl<$Res>
    implements $WorkspaceEventKind_TaskStageChangedCopyWith<$Res> {
  _$WorkspaceEventKind_TaskStageChangedCopyWithImpl(this._self, this._then);

  final WorkspaceEventKind_TaskStageChanged _self;
  final $Res Function(WorkspaceEventKind_TaskStageChanged) _then;

/// Create a copy of WorkspaceEventKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? stage = null,Object? percent = null,}) {
  return _then(WorkspaceEventKind_TaskStageChanged(
stage: null == stage ? _self.stage : stage // ignore: cast_nullable_to_non_nullable
as ProcessingStage,percent: null == percent ? _self.percent : percent // ignore: cast_nullable_to_non_nullable
as int,
  ));
}


}

/// @nodoc


class WorkspaceEventKind_MaterialReady extends WorkspaceEventKind {
  const WorkspaceEventKind_MaterialReady({required this.materialId}): super._();
  

 final  String materialId;

/// Create a copy of WorkspaceEventKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$WorkspaceEventKind_MaterialReadyCopyWith<WorkspaceEventKind_MaterialReady> get copyWith => _$WorkspaceEventKind_MaterialReadyCopyWithImpl<WorkspaceEventKind_MaterialReady>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is WorkspaceEventKind_MaterialReady&&(identical(other.materialId, materialId) || other.materialId == materialId));
}


@override
int get hashCode => Object.hash(runtimeType,materialId);

@override
String toString() {
  return 'WorkspaceEventKind.materialReady(materialId: $materialId)';
}


}

/// @nodoc
abstract mixin class $WorkspaceEventKind_MaterialReadyCopyWith<$Res> implements $WorkspaceEventKindCopyWith<$Res> {
  factory $WorkspaceEventKind_MaterialReadyCopyWith(WorkspaceEventKind_MaterialReady value, $Res Function(WorkspaceEventKind_MaterialReady) _then) = _$WorkspaceEventKind_MaterialReadyCopyWithImpl;
@useResult
$Res call({
 String materialId
});




}
/// @nodoc
class _$WorkspaceEventKind_MaterialReadyCopyWithImpl<$Res>
    implements $WorkspaceEventKind_MaterialReadyCopyWith<$Res> {
  _$WorkspaceEventKind_MaterialReadyCopyWithImpl(this._self, this._then);

  final WorkspaceEventKind_MaterialReady _self;
  final $Res Function(WorkspaceEventKind_MaterialReady) _then;

/// Create a copy of WorkspaceEventKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? materialId = null,}) {
  return _then(WorkspaceEventKind_MaterialReady(
materialId: null == materialId ? _self.materialId : materialId // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class WorkspaceEventKind_TextTailDeferred extends WorkspaceEventKind {
  const WorkspaceEventKind_TextTailDeferred({required this.requestFingerprint, required this.coverage}): super._();


 final  String requestFingerprint;
 final  TailCoverageRecovery coverage;

/// Create a copy of WorkspaceEventKind
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$WorkspaceEventKind_TextTailDeferredCopyWith<WorkspaceEventKind_TextTailDeferred> get copyWith => _$WorkspaceEventKind_TextTailDeferredCopyWithImpl<WorkspaceEventKind_TextTailDeferred>(this, _$identity);



@override
bool operator ==(Object other) {
  return identical(this, other) || (other.runtimeType == runtimeType&&other is WorkspaceEventKind_TextTailDeferred&&(identical(other.requestFingerprint, requestFingerprint) || other.requestFingerprint == requestFingerprint)&&(identical(other.coverage, coverage) || other.coverage == coverage));
}


@override
int get hashCode => Object.hash(runtimeType,requestFingerprint,coverage);

@override
String toString() {
  return 'WorkspaceEventKind.textTailDeferred(requestFingerprint: $requestFingerprint, coverage: $coverage)';
}


}

/// @nodoc
abstract mixin class $WorkspaceEventKind_TextTailDeferredCopyWith<$Res> implements $WorkspaceEventKindCopyWith<$Res> {
  factory $WorkspaceEventKind_TextTailDeferredCopyWith(WorkspaceEventKind_TextTailDeferred value, $Res Function(WorkspaceEventKind_TextTailDeferred) _then) = _$WorkspaceEventKind_TextTailDeferredCopyWithImpl;
@useResult
$Res call({
 String requestFingerprint, TailCoverageRecovery coverage
});




}
/// @nodoc
class _$WorkspaceEventKind_TextTailDeferredCopyWithImpl<$Res>
    implements $WorkspaceEventKind_TextTailDeferredCopyWith<$Res> {
  _$WorkspaceEventKind_TextTailDeferredCopyWithImpl(this._self, this._then);

  final WorkspaceEventKind_TextTailDeferred _self;
  final $Res Function(WorkspaceEventKind_TextTailDeferred) _then;

/// Create a copy of WorkspaceEventKind
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? requestFingerprint = null,Object? coverage = null,}) {
  return _then(WorkspaceEventKind_TextTailDeferred(
requestFingerprint: null == requestFingerprint ? _self.requestFingerprint : requestFingerprint // ignore: cast_nullable_to_non_nullable
as String,coverage: null == coverage ? _self.coverage : coverage // ignore: cast_nullable_to_non_nullable
as TailCoverageRecovery,
  ));
}


}

// dart format on
