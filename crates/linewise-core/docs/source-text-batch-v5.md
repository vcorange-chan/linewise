# V5 semantic text first contract

V5 adds `BatchTextRecipe::SemanticTextFirstV5` (`semantic_text_first_v5`) and the independent `process_source_text_batch_v1` operation. V1–V4 requests, prompts and saved jobs remain frozen. This foundation does not enable V5 admission or alter App/media/ASR execution.

The primary route remains the shared `text_processing` profile; the independent optional reviewer keeps its existing route. Platforms and entry points use the same Rust ownership/validation functions. There is no new provider-specific branch, queue, retry, credential probe, account system or hosted-service implementation.

## Request

```json
{"operation":"process_source_text_batch_v1","recipe":"semantic_text_first_v5","schema_version":1,"language":"en","target_language":"zh","window":{"parent_request_hash":"frozen-parent","source_complete":false},"context_before":["A complete earlier sentence."],"context_after":[],"source_text":"The feature works. Now explain the next step."}
```

`SourceTextBatchRequest` has exactly these fields. Model input contains continuous canonical text, never cue/word arrays or acoustic times. Context is read-only and is never output. Each request is independent. The model copies source slices; it does not calculate offsets, enumerate word indices, generate times, echo identity hashes or retain cross-request state.

Separate V5 limits: source 12,000 Unicode scalars; compact input 64 KiB; decoded content 128 KiB; combined context 1,024 scalars. The HTTP JSON-escaped envelope is bounded to 192 KiB. Existing request/item/cue budgets are unchanged for old operations. No blind `max_tokens` field is introduced. Neither one request per ten minutes nor model-internal progress is promised.

## Source plan and response

`SourceTextPlan::from_fragments(&[String])` uses the existing script-aware cue text join. Existing punctuation/whitespace is retained in `raw_text`; any derived join separator belongs to no original fragment. `fragments` maps each original fragment exactly to its raw UTF-8 byte range, including empty fragments. The original ASR subtitle remains separately immutable.

`source_text` is a derived canonical view: interior Unicode whitespace runs become one ASCII space and outer whitespace is omitted. Case, punctuation, numbers, repetitions and all other scalars remain exact. `characters` records canonical scalar ranges to original raw ranges; `raw_span_for` projects only exact scalar-aligned spans. These offsets are internal Rust data, not model-generated fields.

```json
{"schema_version":1,"sentences":[{"source_text":"The feature works.","edit_script":null,"translation":"..."},{"source_text":"Now explain the next step.","edit_script":null,"translation":"..."}]}
```

`validate_source_text_response(plan,response)` checks schema and strict full, ordered, non-whitespace scalar coverage. No search-ahead, fuzzy comparison, sorting, deduplication, punctuation repair, omission or invented tail is accepted. English words/contractions, dotted abbreviations, decimals and grapheme clusters cannot be split internally. An erroneous no-space period between full words can be a semantic sentence boundary. A source fragment may become multiple sentences irrespective of acoustic boundary availability.

It returns `SourceSentenceSpan`: `canonical_span` identifies the exact adopted canonical sentence (excluding outer spaces); `raw_span` partitions the complete raw source without gaps, assigning leading whitespace to the following sentence and final whitespace to the final sentence; `source_text`/`raw_text` are the corresponding exact slices. The caller can intersect raw spans with original fragment ranges before mapping existing word evidence or requesting local alignment. A text ownership span is not acoustic evidence.

## Optional fields and text basis

`SourceTextSentence` preserves field presence and original JSON via the V3 `BatchOptionalField`/`RawValue` contract. `edit_script` is canonical; `script` is accepted only alone as a legacy alias. Both aliases (even null), invalid shapes and internal duplicate program keys are rejected locally. Invalid cleanup discards only that sentence cleanup and associated MT; invalid MT alone retains a well-formed cleanup proposal. Valid ownership never becomes an entire-window failure merely because an optional field is invalid.

`decode_auxiliary_for(span)` binds edit coordinates to the exact adopted canonical `span.source_text`. If response whitespace differs, ownership can remain valid; a script with coordinates for the differing source spelling is rejected with its associated MT. No script coordinates are shifted or repaired. Scripts are never directly applied to raw text containing different original whitespace. Source coverage, edit operation legality/evidence and final selected-text translation binding still require the existing App guard before adoption.

V5 input provides no word-index/acoustic grounding: any non-null `ts` or `grounded` is rejected locally. Subsequent evidence/alignment decisions belong to shared App/media logic. A well-formed text-only delete/substitute proposal can later be bound by the program to exact existing word evidence before the original guard runs. A model-supplied illegal acoustic field is never repaired into success. With no reliable evidence, reject only that optional cleanup and its associated MT, retain the raw sentence and use the existing bounded translation fallback. This text-only request cannot claim or fabricate acoustic evidence.

An empty target language requires no translation and no MT route. Optional service failures/empty results follow the accepted processor-result fallback policy, with no unknown-send retry. A larger source is windowed by the caller; the program holds the last unpublished original source span and resubmits it only as part of a new independent continuation window under the existing bounded pending policy. The model must include the entire supplied tail; no new state machine is introduced by this contract.

## Developer probe

The existing `probe_text_batch` accepts V5 request files through the same single-send path and saves original HTTP bytes before decoding. Its summaries contain only counts, hashes, elapsed time, ownership/auxiliary status. The saved-body decoder also recognizes V5 without configuration, credentials or network. Probe validation is not acoustic, semantic-quality, media-adoption or GUI acceptance.


## Optional independent source review before alignment

`ReviewSourceTextBatchRequest` is a separate versioned request; the primary `SourceTextBatchRequest` and its prompt remain byte-for-byte unchanged. Its `operation` is `review_source_text_batch_v1`, `recipe` remains `semantic_text_first_v5`, and explicit policy fields are `review_recipe: source_text_review_v1` and `thinking_recipe: enabled_v1`. It includes the same language/target/window/context/source_text fields plus `processor_plan: Vec<ProcessorTextSentence>`. Each input plan row has canonical `source_text`, `edit_script: Option<EditScript>` and `translation: Option<String>`. There is no Material, cue, word or timing placeholder.

The review request validates the whole processor source partition with the same Core ownership rules before dispatch. Processor rows must match adopted canonical text; supplied edits cannot contain acoustic indices/grounding; targetless input cannot contain MT. The existing V5 input budget includes the entire processor_plan; it is not silently relaxed or truncated.

The route reuses optional `verify_equivalence`, never the canonical primary route as a fallback. `ReviewBatch` and the new source-review role explicitly enable thinking only for the already-supported DeepSeek dialect. Generic compatible services receive no guessed reasoning field; historical `VerifyEquivalence` retains its configured options. No new setting/route/config field or feature-page availability call is added.

The result is the same `SourceTextBatchResponse` with a COMPLETE `sentences` plan, not a corrections list. `validate_source_text_response` can accept corrected source sentence boundaries before audio mapping; the strict original coverage and `decode_auxiliary_for` guards still apply. Empty/failed/invalid ownership results must preserve the original processor plan; optional field errors remain local. No unknown request is automatically resent.

Required integration order is **primary source plan -> optional source reviewer -> exact selected text/edits -> existing-word evidence reuse or local CTC -> material/media publication**. The source reviewer must not run as well as the old post-alignment per-material review for the same new selection. This Core/provider batch does not implement that App ordering, change admission defaults or certify an end-to-end review result; the old post-alignment `ReviewBatch` alone does not satisfy this contract.


New admission may select V5 only when `RawProvider::supports_source_text_batch(include_translation)` explicitly returns true. Its default is false even for custom adapters advertising legacy `text_batch_capability().joint`; old mocks/adapters therefore keep their old recipe unless separately updated. HttpRegistry declares support only when its configured group/cleanup/(optional MT) effective services match. The pure flag does not change HTTP configuration identity, request bytes, old jobs or authorize any probe/resend.
