import 'dart:io';
import 'dart:typed_data';

/// Copy a user-selected model without loading its weights. A published path
/// means the stream finished and its basic Whisper GGML header was checked;
/// full weight/runtime compatibility is checked by the native model loader.
Future<String> importLocalWhisperModel({
  required Stream<List<int>> bytes,
  required Directory folder,
  required String filename,
  required String version,
  int? expectedBytes,
}) => _importLocalModel(
  bytes: bytes,
  folder: folder,
  filename: filename,
  version: version,
  expectedBytes: expectedBytes,
  validate: _validateWhisperHeader,
);

/// The shared native inspector checks the copied ONNX container and recipe
/// without constructing an inference session. Publish only after it returns.
Future<String> importLocalAlignmentModel({
  required Stream<List<int>> bytes,
  required Directory folder,
  required String filename,
  required String version,
  required Future<void> Function(File) validate,
  int? expectedBytes,
}) => _importLocalModel(
  bytes: bytes,
  folder: folder,
  filename: filename,
  version: version,
  expectedBytes: expectedBytes,
  validate: validate,
);

Future<String> _importLocalModel({
  required Stream<List<int>> bytes,
  required Directory folder,
  required String filename,
  required String version,
  required Future<void> Function(File) validate,
  int? expectedBytes,
}) async {
  await folder.create(recursive: true);
  final safeName = filename.replaceAll(RegExp(r'[\\/]'), '_');
  final target = File('${folder.path}/$version-$safeName');
  final partial = File('${target.path}.part');
  if (await target.exists() || await partial.exists()) {
    throw const FileSystemException('Model import version already exists');
  }
  IOSink? sink;
  try {
    sink = partial.openWrite();
    var count = 0;
    await sink.addStream(
      bytes.map((chunk) {
        count += chunk.length;
        return chunk;
      }),
    );
    await sink.flush();
    await sink.close();
    sink = null;
    if (count == 0 || (expectedBytes != null && count != expectedBytes)) {
      throw const FormatException('Model copy length differs from selection');
    }
    await validate(partial);
    await partial.rename(target.path);
    return target.path;
  } finally {
    try {
      await sink?.close();
    } finally {
      if (await partial.exists()) await partial.delete();
    }
  }
}

Future<void> _validateWhisperHeader(File partial) async {
  final file = await partial.open();
  late Uint8List header;
  try {
    header = await file.read(48);
  } finally {
    await file.close();
  }
  // Pinned whisper.cpp model loader: magic + eleven little-endian int32
  // hparams. Quantized GGML models use the same magic/header layout.
  if (await partial.length() <= 48 || header.length != 48) {
    throw const FormatException('Model header is incomplete');
  }
  final values = ByteData.sublistView(header);
  if (values.getUint32(0, Endian.little) != 0x67676d6c ||
      List.generate(
        10,
        (i) => values.getInt32(4 + i * 4, Endian.little),
      ).any((value) => value <= 0) ||
      values.getInt32(12, Endian.little) !=
          values.getInt32(28, Endian.little) ||
      values.getInt32(44, Endian.little) < 0) {
    throw const FormatException('Not a supported Whisper GGML model header');
  }
}
