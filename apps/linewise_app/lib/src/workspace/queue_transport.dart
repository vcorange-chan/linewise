import 'dart:io';

import 'outbox.dart';

const offlineEnglishTextProcessing = 'offline_english_sentences_v1';
const offlineEnglishSentenceBoundariesV2 =
    'offline_english_sentence_boundaries_v2';

bool isOfflineEnglishTextProcessing(String? value) =>
    value == offlineEnglishTextProcessing ||
    value == offlineEnglishSentenceBoundariesV2;

/// Typed JSON transport only. Lifecycle, FIFO, cancellation, provider identity
/// and permission to resume are decided by shared Rust.
bool isQueueSubmission(String route) =>
    route == 'queue_import' ||
    route == 'queue_prepare' ||
    route == 'queue_audio';

Future<dynamic> submitProcessing(
  PendingWrite request,
  Future<dynamic> Function(Map<String, dynamic>) query, {
  Future<void> Function()? beforeSubmit,
}) async {
  if (request.displayName != null && request.defaultDisplayName != null) {
    throw const FormatException(
      'Explicit and default names are mutually exclusive',
    );
  }
  final accepted = await query({
    'queue_get': {'request_id': request.id},
  });
  if (accepted != null) return accepted;
  await beforeSubmit?.call();
  return query({
    'queue_submit': {
      'command': await processingCommand(request),
      'now_ms': request.createdAt,
      if (request.displayName != null) 'display_name': request.displayName,
      if (request.defaultDisplayName != null)
        'default_display_name': request.defaultDisplayName,
    },
  });
}

Future<Map<String, dynamic>> processingCommand(PendingWrite request) async {
  final payload = request.payload;
  switch (request.route) {
    case 'queue_import':
      if (payload['format'] == 'txt') {
        final String command;
        switch (payload['text_processing']) {
          case null:
            command = payload['native_alignment_config'] is Map
                ? 'native_text_file'
                : 'text_file';
          case offlineEnglishTextProcessing:
          case offlineEnglishSentenceBoundariesV2:
            if (payload['native_alignment_config'] is! Map) {
              throw const FormatException('本地英文文稿缺少已保存的对齐配置。');
            }
            if (payload['text_processing'] ==
                offlineEnglishSentenceBoundariesV2) {
              final evaluation =
                  (payload['native_alignment_config'] as Map)['evaluation'];
              if (evaluation is! Map ||
                  evaluation['sentence_boundaries_v2'] is! Map) {
                throw const FormatException('本地英文句级对齐缺少已保存的处理配置。');
              }
            }
            command = 'offline_native_text_file';
          default:
            throw const FormatException('未知的 TXT 文稿处理方式。');
        }
        return {
          command: {
            'request': {
              'idempotency_key': request.id,
              'source_path': payload['source_path'],
              'language': payload['language'],
              'audio_path': payload['audio_path'],
            },
            'config':
                payload['native_alignment_config'] ??
                payload['alignment_config'],
          },
        };
      }
      final subtitleRequest = {
        'idempotency_key': request.id,
        'source': await File(payload['source_path'] as String).readAsBytes(),
        'format': payload['format'],
        'language': payload['language'],
        'media_duration_ms': null,
      };
      if (payload['subtitle_media_config'] is Map) {
        return {
          payload['native_subtitle_media'] == true
              ? 'native_subtitle_media'
              : 'subtitle_media': {
            'request': subtitleRequest,
            'config': payload['subtitle_media_config'],
          },
        };
      }
      return {
        'subtitle': {'request': subtitleRequest},
      };
    case 'queue_prepare':
      // The recipe is part of the durable intent. Historical pending requests
      // without it must keep the exact legacy command shape on retry.
      final prepare = Map<String, dynamic>.from(payload);
      final recipe = prepare.remove('translation_recipe');
      return {
        'prepare': {
          'request': {...prepare, 'request_id': request.id},
          'translation_recipe': ?recipe,
        },
      };
    case 'queue_audio':
      return {
        payload['native_config'] == null
            ? 'audio_source'
            : 'native_audio_source': {
          'request': {
            'idempotency_key': request.id,
            'source_path': payload['source_path'],
            'language': payload['language'],
            // Frozen in the original intent. Absence preserves historical
            // request JSON; retries never add a language or recipe default.
            if (payload.containsKey('preparation'))
              'preparation': payload['preparation'],
            if (payload.containsKey('sentence_policy'))
              'sentence_policy': payload['sentence_policy'],
          },
          'config': payload['native_config'] ?? payload['whisper_config'],
        },
      };
    default:
      throw UnsupportedError('Unknown queue submission route');
  }
}
