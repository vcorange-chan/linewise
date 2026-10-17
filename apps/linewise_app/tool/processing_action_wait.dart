import 'package:linewise_app/src/workspace/controller.dart';

/// Button callbacks return before the queue command is acknowledged. Wait for
/// that acknowledgement before treating the old terminal projection as final.
Future<void> waitProcessingAction(
  WorkspaceController controller,
  String requestId, {
  Duration timeout = const Duration(seconds: 30),
}) async {
  final elapsed = Stopwatch()..start();
  while (controller.queueActionsInFlight.contains(requestId)) {
    if (elapsed.elapsed >= timeout) {
      throw StateError(
        'Original queue action was not acknowledged: $requestId',
      );
    }
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}
