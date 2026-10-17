import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

// Independent SQLite/raw oracle. Exact original raw remains in the owned run;
// checked-in summaries must contain hashes/statistics, not course text.
const _oracleScript = r'''
import hashlib,json,math,pathlib,re,sqlite3,struct,sys,wave
p=pathlib.Path(sys.argv[1]).resolve(); request_id=sys.argv[2]
sha=lambda b:hashlib.sha256(b).hexdigest()
c=sqlite3.connect(p.as_uri()+'?mode=ro',uri=True); c.row_factory=sqlite3.Row
plans=list(c.execute('SELECT * FROM asr_plans WHERE request_id=?',(request_id,)))
assert len(plans)==1
row=plans[0]; plan=json.loads(row['plan']); plan_id=row['plan_id']
assert sha(row['plan'])==row['plan_hash']==plan_id
assert plan['sample_rate']==16000 and plan['channels']==1
assert plan['total_frames']==540800 and plan['chunk_frames']==480000
assert plan['context_policy']=='independent'
assert plan['model_hash']=='9ecf779972d90ba49c06d968637d720dd632c55bbf19d441fb42bf17a411e794'
assert row['next_index']==row['revision']==2 and row['next_frame']==540800
assert row['manifest'] is not None and sha(row['manifest'])==row['manifest_hash']
ms=lambda v:math.floor(v*1000+0.5)
f32=lambda v:struct.unpack('<I',struct.pack('<f',v))[0]
def bits(cues):
 for cue in cues:
  for word in cue['words']: word['confidence']=f32(word['confidence'])
 return cues
expected=[]; chunks=[]; chain=plan_id
for index,r in enumerate(c.execute('SELECT * FROM asr_chunks WHERE plan_id=? ORDER BY chunk_index',(plan_id,))):
 assert index==r['chunk_index'] and r['accepted']==1
 receipt=json.loads(r['receipt']); raw=bytes(r['raw']); wire=json.loads(raw)
 assert sha(r['receipt'])==r['receipt_hash']
 assert sha(raw)==r['raw_hash']==receipt['raw_hash'] and len(raw)==receipt['raw_len']
 window={'index':index,'start_frame':index*480000,'end_frame':min((index+1)*480000,540800)}
 assert wire['version']==2 and wire['complete'] is True
 assert receipt['window']==wire['window']==window
 assert receipt['plan_id']==wire['plan_id']==plan_id
 assert receipt['execution']==wire['execution'] and wire['execution']['request_id']==request_id
 assert receipt['previous_chain_hash']==chain
 chain=sha(json.dumps([plan_id,window,chain,receipt['raw_hash'],receipt['raw_len']],separators=(',',':'),ensure_ascii=False).encode())
 assert chain==receipt['chain_hash']
 text=raw.decode(); begin=re.search(r'"response"\s*:\s*',text).end()
 response,end=json.JSONDecoder().raw_decode(text[begin:])
 assert sha(text[begin:begin+end].encode())==wire['response_sha256']
 assert response==wire['response']
 limit=(window['end_frame']-window['start_frame'])/16000
 offset=ms(window['start_frame']/16000)
 def within(item):
  return all(isinstance(item.get(k),(int,float)) and math.isfinite(item[k]) and 0<=item[k]<=limit for k in ['start','end'])
 for original_index,segment in enumerate(response['segments']):
  assert within(segment)
  words=segment.get('words',[])
  if segment['text']=='' and not words and segment['start']==segment['end']: continue
  start,end=ms(segment['start']),ms(segment['end']); assert start<end
  projected=[]; previous=start
  for word in words:
   left,right=ms(word['start']),ms(word['end'])
   probability=struct.unpack('<f',struct.pack('<f',word['probability']))[0]
   if not (left<right and left>=previous and left>=start and right<=end and math.isfinite(probability) and 0<=probability<=1):
    projected=[]; break
   projected.append({'start_ms':left+offset,'end_ms':right+offset,'text':word['word'],'confidence':f32(probability)})
   previous=right
  if projected and not all(within(word) for word in words): projected=[]
  expected.append({'id':original_index|(index<<32),'start_ms':start+offset,'end_ms':end+offset,'text':segment['text'],'words':projected})
 chunks.append({'window':window,'receipt_hash':r['receipt_hash'],'raw_hash':r['raw_hash'],'response_sha256':wire['response_sha256'],'accepted':True})
assert len(chunks)==2 and chain==row['chain_hash']
materials=list(c.execute('SELECT json FROM materials')); assert len(materials)==1
material=json.loads(materials[0][0]); assert material['raw']['lang']=='en'
actual=bits(material['raw']['cues'])
assert actual==expected, 'Saved raw must independently reproduce complete original cue/word projection'
assert len(material['sentences'])>0
assert ''.join(s['raw_text'] for s in material['sentences'])==''.join(cue['text'] for cue in material['linear']['cues'])
stages=[]
for r in c.execute('SELECT record,record_hash FROM native_stages WHERE request_id=?',(request_id,)):
 assert sha(r['record'])==r['record_hash']; record=json.loads(r['record'])
 assert record['state']=='stopped' and record['stop']['key']==record['key']
 stages.append(record)
assert len(stages)==1 and stages[0]['request']['operation']['kind']=='transcribe'
pcm=stages[0]['request']['operation']['pcm']; pcm_path=pathlib.Path(pcm['path'])
assert sha(pcm_path.read_bytes())==pcm['sha256']==plan['source_pcm_hash']
with wave.open(str(pcm_path),'rb') as w:
 assert w.getnframes()==540800 and w.getframerate()==16000 and w.getnchannels()==1 and w.getsampwidth()==2
 assert sha(w.readframes(w.getnframes()))=='72e5ac090288b9bd3f6320fd990697221f85a862cb1f42ec1cfdc46b3261a69e'
bindings=list(c.execute('SELECT binding,binding_hash FROM native_execution_processes WHERE request_id=?',(request_id,)))
assert len(bindings)==1 and sha(bindings[0]['binding'])==bindings[0]['binding_hash']
assert json.loads(bindings[0]['binding'])['runner']['pid']!=json.loads(bindings[0]['binding'])['coordinator']['pid']
tables={}
for name, in c.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"):
 if name in ['processing_worker','sqlite_sequence']: continue
 encoded=[]
 for values in c.execute('SELECT * FROM "'+name+'"'):
  encoded.append(json.dumps([{'bytes_hex':v.hex()} if isinstance(v,bytes) else v for v in values],ensure_ascii=False,separators=(',',':')))
 tables[name]={'rows':len(encoded),'rowset_sha256':sha('\n'.join(sorted(encoded)).encode())}
for r in c.execute('SELECT hash,bytes FROM raw_responses'): assert sha(r['bytes'])==r['hash']
assert tables['processing_jobs']['rows']==1 and tables['processing_commands']['rows']==1
assert tables['materials']['rows']==1
print(json.dumps({'plan':plan,'plan_id':plan_id,'chain_hash':chain,'manifest_hash':row['manifest_hash'],'chunks':chunks,'tables':tables,'material_sha256':sha(materials[0][0].encode()),'cue_count':len(expected),'word_count':sum(len(cue['words']) for cue in expected),'stages':stages,'binding':json.loads(bindings[0]['binding'])},ensure_ascii=False))
''';

// A separate lightweight observer holds the actual bound Python HANDLE from
// live birth-token validation until signalled. Cancellation ACK is not exit.
const _observerScript = r'''
import ctypes,ctypes.wintypes as w,json,pathlib,sqlite3,sys,threading,time
db=pathlib.Path(sys.argv[1]).resolve(); request_id=sys.argv[2]; folder=pathlib.Path(sys.argv[3]); done=threading.Event()
k=ctypes.WinDLL('kernel32',use_last_error=True)
k.OpenProcess.argtypes=[w.DWORD,w.BOOL,w.DWORD]; k.OpenProcess.restype=w.HANDLE
k.GetProcessTimes.argtypes=[w.HANDLE,ctypes.POINTER(w.FILETIME),ctypes.POINTER(w.FILETIME),ctypes.POINTER(w.FILETIME),ctypes.POINTER(w.FILETIME)]; k.GetProcessTimes.restype=w.BOOL
k.WaitForSingleObject.argtypes=[w.HANDLE,w.DWORD]; k.WaitForSingleObject.restype=w.DWORD
k.CloseHandle.argtypes=[w.HANDLE]; k.CloseHandle.restype=w.BOOL
p=ctypes.WinDLL('psapi',use_last_error=True)
class Memory(ctypes.Structure):
 _fields_=[('cb',w.DWORD),('PageFaultCount',w.DWORD),('PeakWorkingSetSize',ctypes.c_size_t),('WorkingSetSize',ctypes.c_size_t),('QuotaPeakPagedPoolUsage',ctypes.c_size_t),('QuotaPagedPoolUsage',ctypes.c_size_t),('QuotaPeakNonPagedPoolUsage',ctypes.c_size_t),('QuotaNonPagedPoolUsage',ctypes.c_size_t),('PagefileUsage',ctypes.c_size_t),('PeakPagefileUsage',ctypes.c_size_t),('PrivateUsage',ctypes.c_size_t)]
p.GetProcessMemoryInfo.argtypes=[w.HANDLE,ctypes.POINTER(Memory),w.DWORD];p.GetProcessMemoryInfo.restype=w.BOOL
def stop_reader():
 sys.stdin.buffer.read(); done.set()
reader=threading.Thread(target=stop_reader);reader.start()
handles={}; observations=[]; deadline=None; started=time.monotonic(); last_sample=0
try:
 while True:
  if db.exists():
   try:
    with sqlite3.connect(db.as_uri()+'?mode=ro',uri=True,timeout=1) as c:
     bindings=[json.loads(row[0]) for row in c.execute('SELECT binding FROM native_execution_processes WHERE request_id=?',(request_id,))]
    for binding in bindings:
     for role in ['coordinator','runner']:
      process=binding[role]; identity=(process['pid'],process['start_token'],role)
      if identity not in handles:
       handle=k.OpenProcess(0x100000|0x1000|0x10,False,process['pid'])
       if not handle: raise RuntimeError('Could not acquire live original bound process HANDLE; evidence unavailable')
       creation,exit_time,kernel,user=w.FILETIME(),w.FILETIME(),w.FILETIME(),w.FILETIME()
       if not k.GetProcessTimes(handle,ctypes.byref(creation),ctypes.byref(exit_time),ctypes.byref(kernel),ctypes.byref(user)):
        k.CloseHandle(handle);raise ctypes.WinError(ctypes.get_last_error())
       token=f'filetime:{((creation.dwHighDateTime<<32)|creation.dwLowDateTime):016x}'
       if token!=process['start_token']:
        k.CloseHandle(handle);raise RuntimeError('Bound PID reused or wrong durable birth token')
       handles[identity]=handle
       observations.append({'kind':'bound_live_handle_opened','pid':identity[0],'start_token':token,'role':role,'elapsed':time.monotonic()-started})
   except sqlite3.OperationalError as error:
    if 'no such table' not in str(error) and 'locked' not in str(error): raise
  if time.monotonic()-last_sample>=1:
   last_sample=time.monotonic()
   for identity,handle in handles.items():
    wait=k.WaitForSingleObject(handle,0)
    if wait not in [0,258]: raise RuntimeError('Cannot establish actual runner wait state')
    sample={'kind':'memory','pid':identity[0],'start_token':identity[1],'role':identity[2],'elapsed':time.monotonic()-started,'handle_signalled':wait==0}
    if wait==258:
     memory=Memory();memory.cb=ctypes.sizeof(memory)
     if p.GetProcessMemoryInfo(handle,ctypes.byref(memory),memory.cb):
      sample.update(working_set_bytes=memory.WorkingSetSize,private_bytes=memory.PrivateUsage,peak_working_set_bytes=memory.PeakWorkingSetSize)
     elif k.WaitForSingleObject(handle,0)==0: sample['handle_signalled']=True
     else: raise ctypes.WinError(ctypes.get_last_error())
    observations.append(sample)
  if done.is_set():
   deadline=deadline or time.monotonic()+60
   runners=[h for identity,h in handles.items() if identity[2]=='runner']
   if runners and all(k.WaitForSingleObject(h,0)==0 for h in runners): break
   if time.monotonic()>deadline: raise RuntimeError('No real bound runner exit evidence within shutdown budget')
  time.sleep(.05)
 reader.join()
 for identity,handle in handles.items():
  if identity[2]=='runner':
   assert k.WaitForSingleObject(handle,0)==0
   observations.append({'kind':'actual_runner_handle_signalled','pid':identity[0],'start_token':identity[1]})
 evidence={'observations':observations,'runner_handles':len(runners),'all_actual_runner_handles_signalled':True,'stdin_reader_joined':True,'scope':'Bound coordinator (headless or Flutter test process) and Python, not complete GUI'}
 (folder/'process-observations.json').write_text(json.dumps(evidence,indent=2),encoding='utf-8')
 print(json.dumps(evidence))
finally:
 for handle in handles.values(): k.CloseHandle(handle)
''';

/// Real inference is deliberately opt-in. The loopback server below supplies
/// only deterministic grouping; it is not a semantic/model quality oracle.
class _GroupingFixture {
  _GroupingFixture(this.server) {
    server.listen((request) async {
      try {
        final wire = _map(jsonDecode(await utf8.decoder.bind(request).join()));
        final input = _map(
          jsonDecode(wire['messages'][1]['content'] as String),
        );
        calls.add({'wire': wire, 'input': input});
        expect(input['operation'], 'group_fragments');
        final body = input['mode'] == 'grouping_seam'
            ? {'decision': 'keep'}
            : {
                'groups': [
                  for (var i = 0; i < (input['cues'] as List).length; i++) [i],
                ],
              };
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {'content': jsonEncode(body)},
              },
            ],
          }),
        );
        await request.response.close();
      } catch (error, stack) {
        errors.add('$error\n$stack');
        request.response.statusCode = 500;
        await request.response.close();
      }
    });
  }
  final HttpServer server;
  final calls = <Map<String, dynamic>>[];
  final errors = <String>[];
  Map<String, dynamic> get config => {
    'profiles': [
      {
        'id': 'grouping-fixture',
        'endpoint': 'http://127.0.0.1:${server.port}/v1/chat/completions',
        'model': 'explicit-singleton-protocol-fixture',
        'credential_ref': 'LINEWISE_REAL_SHORT_ASR_FIXTURE',
        'timeout_ms': 10000,
      },
    ],
    'routes': {'group_fragments': 'grouping-fixture'},
  };
}

class _Rpc {
  _Rpc(this.process) {
    process.stdout
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen(
          (line) {
            final message = _map(jsonDecode(line));
            pending.remove(message['id'])?.complete(message);
          },
          onError: (Object error, StackTrace stack) {
            for (final request in pending.values) {
              request.completeError(error, stack);
            }
            pending.clear();
          },
          onDone: () {
            for (final request in pending.values) {
              request.completeError(StateError('Owned headless stdout closed'));
            }
            pending.clear();
          },
        );
    process.stderr.transform(utf8.decoder).listen(diagnostics.write);
  }
  final Process process;
  final diagnostics = StringBuffer();
  final pending = <int, Completer<Map<String, dynamic>>>{};
  var serial = 0;
  Future<dynamic> call(String method, dynamic params) async {
    final id = ++serial;
    final request = Completer<Map<String, dynamic>>();
    pending[id] = request;
    process.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': method,
        'params': params,
      }),
    );
    await process.stdin.flush();
    final response = await request.future.timeout(const Duration(minutes: 2));
    expect(response['error'], isNull, reason: jsonEncode(response));
    return response['result'];
  }

  Future<dynamic> query(Map<String, dynamic> command) =>
      call('workspace_command', command);
  Future<void> close() async {
    await process.stdin.close();
    expect(
      await process.exitCode.timeout(const Duration(minutes: 2)),
      0,
      reason: diagnostics.toString(),
    );
    expect(pending, isEmpty);
  }
}

Future<dynamic> _ffi(Map<String, dynamic> command) async =>
    jsonDecode(await native.workspaceCommand(commandJson: jsonEncode(command)));

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final env = Platform.environment;
  final ready =
      Platform.isWindows &&
      env['LINEWISE_REAL_SHORT_ASR'] == '1' &&
      [
        'LINEWISE_FFI_LIBRARY',
        'LINEWISE_HEADLESS_EXE',
        'LINEWISE_CONTRACT_PYTHON',
        'LINEWISE_SHORT_ASR_PREPARATION',
        'LINEWISE_WHISPER_CLI',
        'LINEWISE_FFMPEG',
        'LINEWISE_FFPROBE',
        'LINEWISE_WHISPER_MODEL_DIR',
      ].every((key) => env[key]?.isNotEmpty == true);
  test(
    'real AudioSource and AudioPcm independent FFI/RPC first calls and durable replay',
    () async {
      final preparation = _map(
        jsonDecode(
          await File(env['LINEWISE_SHORT_ASR_PREPARATION']!).readAsString(),
        ),
      );
      expect(preparation['inference_started'], false);
      expect(preparation['source']['frames'], 540800);
      expect(
        preparation['source']['pcm_payload_sha256'],
        preparation['decoded']['pcm_payload_sha256'],
      );
      final suite = await Directory('build/native-audio-success-contract')
          .absolute
          .create(recursive: true);
      final run = await suite.createTemp('actual-');
      final fixture = _GroupingFixture(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
      );
      final services = await File('${run.path}/services.json')
          .writeAsString(jsonEncode(fixture.config));
      final oracleScript = await File('${run.path}/oracle.py')
          .writeAsString(_oracleScript, flush: true);
      final observerScript = await File('${run.path}/observer.py')
          .writeAsString(_observerScript, flush: true);
      await File('${run.path}/control.json')
          .writeAsString(jsonEncode({'cancel': false}), flush: true);
      final cases = <Map<String, dynamic>>[];
      _Rpc? currentRpc;
      var ffiOpened = false;
      Map<String, dynamic>? active;
      Future<dynamic> Function(Map<String, dynamic>)? activeQuery;
      await RustLib.init(
        externalLibrary: ExternalLibrary.open(env['LINEWISE_FFI_LIBRARY']!),
      );
      Future<void> openFfi(String db) async {
        await native.openSession(dbPath: db);
        ffiOpened = true;
        await native.configureServices(
          configJson: jsonEncode(fixture.config),
          secretsJson: jsonEncode({
            'LINEWISE_REAL_SHORT_ASR_FIXTURE': 'explicit-loopback-only',
          }),
        );
      }

      Future<_Rpc> openRpc(String db) async {
        final rpc = _Rpc(
          await Process.start(
            env['LINEWISE_HEADLESS_EXE']!,
            ['--db', db, '--config', services.path],
            environment: {
              'LINEWISE_REAL_SHORT_ASR_FIXTURE': 'explicit-loopback-only',
            },
          ),
        );
        currentRpc = rpc;
        return rpc;
      }

      Future<void> closeCurrent() async {
        if (ffiOpened) {
          await native.closeSession();
          ffiOpened = false;
        }
        if (currentRpc != null) {
          await currentRpc!.close();
          currentRpc = null;
        }
      }

      Future<dynamic> inspect(String db, String id) async {
        final result = await Process.run(env['LINEWISE_CONTRACT_PYTHON']!, [
          oracleScript.path,
          db,
          id,
        ]);
        expect(result.exitCode, 0, reason: '${result.stderr}');
        return jsonDecode(result.stdout as String);
      }

      try {
        var serial = 0;
        for (final variant in ['audio_source', 'audio_pcm']) {
          // Both first entries use identical configuration and separate DBs.
          // The shared source cache may reuse an already verified decoded WAV;
          // independent ASR first calls do not imply two independent decodes.
          final config = {
            'executable': env['LINEWISE_WHISPER_CLI']!,
            'ffmpeg': env['LINEWISE_FFMPEG']!,
            'ffprobe_path': env['LINEWISE_FFPROBE']!,
            'model_dir': env['LINEWISE_WHISPER_MODEL_DIR']!,
            'model': 'small',
            'job_root': '${run.path}/$variant-jobs',
          };
          for (final entrance in ['ffi', 'rpc']) {
            final folder = await Directory('${run.path}/$variant-$entrance')
                .create();
            final db = '${folder.path}/state.sqlite';
            final timestamp = DateTime.now().millisecondsSinceEpoch;
            final hex = timestamp.toRadixString(16).padLeft(12, '0');
            final id =
                '${hex.substring(0, 8)}-${hex.substring(8)}-7000-8000-'
                '${(++serial).toString().padLeft(12, '0')}';
            final request = {
              'idempotency_key': id,
              'pcm_path':
                  preparation[variant == 'audio_pcm'
                      ? 'source'
                      : 'flac']['path'],
              'language': 'en',
            };
            final command = {
              variant: {'request': request, 'config': config},
            };
            final submit = {
              'queue_submit': {'command': command, 'now_ms': timestamp},
            };
            // This file must exist before opening/admitting/sending the job.
            await File('${folder.path}/request-before-send.json')
                .writeAsString(jsonEncode(submit), flush: true);
            final observer = await Process.start(
              env['LINEWISE_CONTRACT_PYTHON']!,
              [observerScript.path, db, id, folder.path],
            );
            final observerOut = observer.stdout.transform(utf8.decoder).join();
            final observerErr = observer.stderr.transform(utf8.decoder).join();
            var observerClosed = false;
            try {
              if (entrance == 'ffi') {
                await openFfi(db);
                activeQuery = _ffi;
              } else {
                activeQuery = (await openRpc(db)).query;
              }
              active = {'request_id': id};
              final callsBefore = fixture.calls.length;
              final admitted = await activeQuery(submit);
              final started = DateTime.now();
              Map<String, dynamic> job;
              while (true) {
                job = _map(
                  await activeQuery({
                    'queue_get': {'request_id': id},
                  }),
                );
                await File('${folder.path}/status.json').writeAsString(
                  jsonEncode({
                    'job': job,
                    'elapsed_seconds':
                        DateTime.now().difference(started).inMilliseconds /
                        1000,
                  }),
                  flush: true,
                );
                if (![
                  'queued',
                  'active',
                  'restoring',
                  'cancelling',
                ].contains(job['state'])) {
                  break;
                }
                final control = File('${run.path}/control.json');
                if (control.existsSync() &&
                    _map(jsonDecode(control.readAsStringSync()))['cancel'] ==
                        true &&
                    (job['allowed_actions'] as List).contains('cancel')) {
                  await activeQuery({
                    'queue_cancel': {
                      'request_id': id,
                      'expected_revision': job['revision'],
                    },
                  });
                }
                if (DateTime.now().difference(started) >
                    const Duration(minutes: 20)) {
                  throw StateError(
                    'Owned short inference exceeded its explicit budget',
                  );
                }
                await Future<void>.delayed(const Duration(seconds: 1));
              }
              expect(job['state'], 'completed', reason: jsonEncode(job));
              expect(job['failure'], isNull);
              final result = _map(job['result']);
              final course = await activeQuery({
                'course': {'material_id': result['material_id']},
              });
              final before = await inspect(db, id);
              expect(fixture.calls.length, greaterThan(callsBefore));
              final httpAfter = fixture.calls.length;
              await closeCurrent();
              await observer.stdin.close();
              observerClosed = true;
              expect(
                await observer.exitCode.timeout(const Duration(seconds: 30)),
                0,
                reason: await observerErr,
              );
              final processEvidence = jsonDecode(await observerOut);
              // Reopen the exact completed UUID through the other entrance.
              final Future<dynamic> Function(Map<String, dynamic>) replay;
              if (entrance == 'ffi') {
                replay = (await openRpc(db)).query;
              } else {
                await openFfi(db);
                replay = _ffi;
              }
              expect(await replay(submit), job);
              expect(
                await replay({
                  'course': {'material_id': result['material_id']},
                }),
                course,
              );
              dynamic legacy;
              if (variant == 'audio_source') {
                if (entrance == 'ffi') {
                  legacy = await currentRpc!.call('process_audio', {
                    'request': request,
                    'config': config,
                  });
                } else {
                  final value = await native.processAudio(
                    requestJson: jsonEncode(request),
                    whisperConfigJson: jsonEncode(config),
                    nowMs: PlatformInt64Util.from(timestamp),
                  );
                  legacy = {
                    'material_id': value.materialId,
                    'sentence_count': value.sentenceCount.toInt(),
                  };
                }
                expect(legacy, result);
              }
              final after = await inspect(db, id);
              expect(
                after,
                before,
                reason: 'Replay must not add native/chunk/task/raw/material evidence',
              );
              expect(fixture.calls.length, httpAfter);
              await closeCurrent();
              active = null;
              activeQuery = null;
              cases.add({
                'variant': variant,
                'first_entry': entrance,
                'request': request,
                'config': config,
                'admitted': admitted,
                'completed': job,
                'course': course,
                'oracle': before,
                'cross_entry_replay': {
                  'job': job,
                  'legacy_result': legacy,
                  'additional_http_calls': 0,
                  'business_evidence_unchanged': true,
                },
                'actual_process_exit_observation': processEvidence,
                'elapsed_seconds':
                    DateTime.now().difference(started).inMilliseconds / 1000,
              });
            } finally {
              // No task-name kills, no new UUID/automatic resend on failure.
              if (!observerClosed) {
                if (active != null && activeQuery != null) {
                  final job = _map(await activeQuery({'queue_get': active}));
                  if ((job['allowed_actions'] as List).contains('cancel')) {
                    await activeQuery({
                      'queue_cancel': {
                        'request_id': id,
                        'expected_revision': job['revision'],
                      },
                    });
                  }
                }
                await closeCurrent();
                await observer.stdin.close();
                expect(
                  await observer.exitCode.timeout(const Duration(minutes: 2)),
                  0,
                  reason: await observerErr,
                );
                await observerOut;
              }
            }
          }
        }
      } finally {
        await closeCurrent();
        RustLib.dispose();
        await fixture.server.close(force: true);
        await File('${run.path}/evidence.json').writeAsString(
          const JsonEncoder.withIndent('  ').convert({
            'dll': env['LINEWISE_FFI_LIBRARY'],
            'headless': env['LINEWISE_HEADLESS_EXE'],
            'preparation': preparation,
            'cases': cases,
            'http_receipts': fixture.calls,
            'fixture_errors': fixture.errors,
            'limits': [
              'Four real independent first calls are serialized; model outputs may differ.',
              'Each persisted raw is compared to its own Material; no output normalization.',
              'Grouping is an explicit loopback fixture, not real semantic quality.',
              'Process memory is headless/Python, not complete GUI or 4h performance.',
            ],
          }),
          flush: true,
        );
        // ignore: avoid_print
        print('AUDIO_SUCCESS_CONTRACT_PROOF|${run.path}');
      }
      expect(cases, hasLength(4));
      expect(fixture.errors, isEmpty);
    },
    skip: ready ? false : 'Explicit fixed tools and LINEWISE_REAL_SHORT_ASR=1 required; loads real small model',
    timeout: const Timeout(Duration(minutes: 90)),
  );
}
