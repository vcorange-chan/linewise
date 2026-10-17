import '../rust/api/handshake.dart';

/// 命令通道封装（三通道之一，06 §3.1）。
///
/// 本批仅接线探针命令；业务命令（导入素材 / 开始处理 / 提交听写等）
/// 待 ffi 命令目录扩展后在 [CommandGateway.send] 的 switch 中接入。
/// 壳只封装转发，未接线的命令显式抛错，绝不伪造成功。
sealed class ShellCommand {
  const ShellCommand();

  /// 命令名（对齐 ffi 命令目录命名）。
  String get name;
}

/// 连通性探针：只取号，零副作用。
class PingCommand extends ShellCommand {
  const PingCommand();

  @override
  String get name => 'ping';
}

/// 预留占位：导入素材（本批未接线）。
///
/// TODO(R1)：发送前保存 UUID v7，响应丢失/重试复用该键；
/// Rust 内容哈希另作业务去重键（ADR-CODEX-01 用户批准）。
class ImportMaterialCommand extends ShellCommand {
  const ImportMaterialCommand(this.path);

  final String path;

  @override
  String get name => 'import_material';
}

/// 命令发送唯一出口。
class CommandGateway {
  /// 发送命令并返回原生响应。
  ///
  /// 抛 [UnsupportedError] = 命令面尚未接线；其余异常原样上抛由调用方降级。
  Future<Object?> send(ShellCommand cmd) {
    return switch (cmd) {
      PingCommand() => ping(),
      ImportMaterialCommand() =>
        throw UnsupportedError('命令未接线: ${cmd.name}'),
    };
  }
}
