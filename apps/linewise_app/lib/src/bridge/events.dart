/// Native transport health; actual processing events are app contract snapshots.
sealed class ShellEvent {
  const ShellEvent();
}

class EchoHeartbeat extends ShellEvent {
  const EchoHeartbeat(this.seq, this.payload);
  final BigInt seq;
  final String payload;
}
