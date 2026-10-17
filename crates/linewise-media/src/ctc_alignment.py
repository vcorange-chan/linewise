"""Offline original-TXT forced alignment, bounded audio and CTC trellis windows.
Greedy CTC words provide acoustic anchors only, never replacement text.
"""
import array
import bisect
import json
import os
import re
import sys
import wave
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8")
RATE, STRIDE, RECEPTIVE = 16000, 320, 400
MAX_SECTION_FRAMES, WINDOW_FRAMES = 60 * 50, 50 * 50
MAX_TRELLIS_CELLS = 10_000_000


def result(status, reason=None, subtitle=None):
    return {"status": status, "subtitle": subtitle, "reason": reason}


def original_words(sentences):
    words = []
    for sentence_index, sentence in enumerate(sentences):
        found = list(re.finditer(r"[\w]+(?:['’][\w]+)*", sentence, re.UNICODE))
        if not found:
            raise ValueError("segment_has_no_alignable_words")
        for match in found:
            original = match.group()
            normalized = original.replace("’", "'").upper()
            if not all(char in "ABCDEFGHIJKLMNOPQRSTUVWXYZ'" for char in normalized):
                raise ValueError("characters_not_in_installed_model")
            words.append((sentence_index, original, normalized))
    return words


def partition(words, recognized, frame_count):
    """Advance original-text position from acoustic character context in order.

    CTC may merge AUDIO TEST or split TIMELINE. Ignore those word-boundary
    differences when locating anchors, but use real recognized-word end frames.
    Never globally match a repeated opening phrase to a later audio occurrence.
    Each chosen section still requires a successful full CTC path afterwards.
    """
    original = "".join(word[2] for word in words)
    starts, ends, length = [], {}, 0
    for index, word in enumerate(words):
        starts.append(length)
        length += len(word[2])
        ends[length] = index + 1
    anchors = []
    target_end = acoustic_end = acoustic_length = 0
    for index, word in enumerate(recognized):
        acoustic_length += len(word[0])
        nearby = recognized[max(0, index - 5):index + 1]
        if len(nearby) < 4 or min(item[3] for item in nearby) < 0.8:
            continue
        context = "".join(item[0] for item in nearby)
        if len(context) < 16:
            continue
        search = max(0, target_end - len(context) + 1)
        limit = min(len(original), target_end + 512 + len(context))
        while search < limit:
            match = original.find(context, search, limit)
            if match < 0:
                break
            candidate = match + len(context)
            target_word_end = ends.get(candidate)
            if target_word_end is not None and target_word_end - bisect.bisect_left(starts, match) >= 4:
                target_delta = candidate - target_end
                acoustic_delta = acoustic_length - acoustic_end
                # Bound unexplained character omissions/insertions, never time.
                # Losing an entire repeated phrase must not silently skip it.
                if abs(target_delta - acoustic_delta) <= 32 + acoustic_delta * 0.2:
                    anchors.append((target_word_end, word[2]))
                    target_end, acoustic_end = candidate, acoustic_length
                break
            search = match + 1
    sections = []
    word_start = frame_start = 0
    while frame_count - frame_start > MAX_SECTION_FRAMES:
        choices = [(word, frame) for word, frame in anchors
                   if word_start < word < len(words)
                   and frame_start + 10 * 50 <= frame <= frame_start + WINDOW_FRAMES]
        if not choices:
            raise ValueError("reliable_long_audio_anchor_unavailable")
        word_end, frame_end = choices[-1]
        sections.append((word_start, word_end, frame_start, frame_end))
        word_start, frame_start = word_end, frame_end
    if word_start >= len(words):
        raise ValueError("remaining_audio_has_no_text_anchor")
    sections.append((word_start, len(words), frame_start, frame_count))
    return sections


def emit_windows(source, model, torch, torchaudio, scratch):
    """20-second input + 1-second context, centre-frame retention, spill to disk.
    Audio never resides in full. 400-sample receptive field / 320 stride give
    global time; retained frames are not allocated according to text length.
    """
    import numpy as np
    frame_count = 0
    total = source.getnframes()
    rate, channels = source.getframerate(), source.getnchannels()
    with scratch.open("wb") as output:
        for start in range(0, total, 20 * rate):
            end = min(start + 20 * rate, total)
            left, right = max(0, start - rate), min(total, end + rate)
            source.setpos(left)
            pcm = array.array("h", source.readframes(right - left))
            if sys.byteorder != "little":
                pcm.byteswap()
            waveform = torch.tensor(pcm, dtype=torch.float32).reshape(-1, channels).mean(1) / 32768
            if rate != RATE:
                waveform = torchaudio.functional.resample(waveform, rate, RATE)
            if waveform.numel() < RECEPTIVE:
                raise ValueError("audio_too_short_for_ctc")
            with torch.inference_mode():
                emission, _ = model(waveform.unsqueeze(0))
                emission = emission[0].log_softmax(-1)
            centres = left * RATE / rate + RECEPTIVE / 2 + STRIDE * torch.arange(emission.size(0))
            retained = emission[(centres >= start * RATE / rate) & (centres < end * RATE / rate)]
            values = retained.numpy().astype(np.float32, copy=False)
            values.tofile(output)
            frame_count += len(values)
    if not frame_count:
        raise ValueError("audio_has_no_ctc_frames")
    return np.memmap(scratch, dtype=np.float32, mode="r", shape=(frame_count, 29))


def greedy_words(emissions, labels):
    """Read coarse evidence only; original TXT is the sole output text."""
    import numpy as np
    words, letters = [], []
    score_sum = score_frames = 0
    start = end = previous = 0
    for base in range(0, len(emissions), 8192):
        block = emissions[base:base + 8192]
        tokens = np.argmax(block, axis=1)
        for offset, token in enumerate(tokens):
            frame, label = base + offset, labels[token]
            if token and label == "|":
                if letters:
                    words.append(("".join(letters), start, end, score_sum / score_frames))
                    letters = []
                    score_sum = score_frames = 0
            elif token:
                if not letters:
                    start = frame
                if token != previous:
                    letters.append(label)
                score_sum += float(np.exp(block[offset, token]))
                score_frames += 1
                end = frame + 1
            previous = token
    if letters:
        words.append(("".join(letters), start, end, score_sum / score_frames))
    return words


def align_section(emissions, words, section, dictionary, torch, torchaudio):
    word_start, word_end, frame_start, frame_end = section
    target = []
    for _, _, text in words[word_start:word_end]:
        if target:
            target.append(dictionary["|"])
        target.extend(dictionary[char] for char in text)
    if (frame_end - frame_start) * len(target) > MAX_TRELLIS_CELLS:
        raise ValueError("alignment_window_working_set_exceeds_limit")
    # Copy only the bounded window: a 4-hour emissions file stays memory mapped.
    values = torch.from_numpy(emissions[frame_start:frame_end].copy()).unsqueeze(0)
    with torch.inference_mode():
        aligned, scores = torchaudio.functional.forced_align(
            values, torch.tensor([target], dtype=torch.int32), blank=0)
        spans = torchaudio.functional.merge_tokens(aligned[0], scores[0].exp(), blank=0)
    if len(spans) != len(target):
        raise RuntimeError("ctc_target_coverage_mismatch")
    evidence, token_offset = [], 0
    for index, word in enumerate(words[word_start:word_end]):
        if index:
            token_offset += 1
        chars = spans[token_offset:token_offset + len(word[2])]
        token_offset += len(word[2])
        first, last = frame_start + chars[0].start, frame_start + chars[-1].end
        start_ms = round((RECEPTIVE / 2 + STRIDE * first - STRIDE / 2) / RATE * 1000)
        end_ms = round((RECEPTIVE / 2 + STRIDE * (last - 1) + STRIDE / 2) / RATE * 1000)
        score = sum(float(char.score) * (char.end - char.start) for char in chars)
        score /= sum(char.end - char.start for char in chars)
        if start_ms >= end_ms or not 0.5 <= score <= 1:
            raise RuntimeError("ctc_evidence_below_threshold")
        evidence.append((word[0], word[1], start_ms, end_ms, score))
    return evidence


def align(request, scratch):
    if request["language"].split("-")[0].lower() != "en":
        return result("unsupported", "language_not_installed")
    model_path = Path(request["model_path"])
    if not model_path.is_file():
        return result("unsupported", "model_not_installed")
    try:
        words = original_words(request["sentences"])
    except ValueError as error:
        return result("unsupported", str(error))
    with wave.open(request["audio_path"], "rb") as source:
        duration = source.getnframes() / source.getframerate()
        if not 0 < duration <= 14400:
            return result("unsupported", "audio_exceeds_four_hours")
        if source.getsampwidth() != 2 or source.getnchannels() not in (1, 2) or not 8000 <= source.getframerate() <= 192000:
            return result("unsupported", "pcm_format_not_supported")
        import torch
        import torchaudio
        torch.set_num_threads(min(4, os.cpu_count() or 1))
        labels = torchaudio.pipelines.WAV2VEC2_ASR_BASE_960H.get_labels()
        dictionary = {label: index for index, label in enumerate(labels)}
        model = torchaudio.models.wav2vec2_base(aux_num_out=len(labels))
        state = torch.load(model_path, map_location="cpu", weights_only=True)
        if state["aux.weight"].shape[0] != 32:
            return result("unsupported", "incompatible_ctc_model_vocabulary")
        keep = [0] + list(range(4, 32))  # official bundle removes fairseq axes 1/2/3
        state["aux.weight"], state["aux.bias"] = state["aux.weight"][keep], state["aux.bias"][keep]
        model.load_state_dict(state)
        del state
        model.eval()
        emissions = emit_windows(source, model, torch, torchaudio, scratch)
    recognized = greedy_words(emissions, labels) if len(emissions) > MAX_SECTION_FRAMES else []
    try:
        sections = partition(words, recognized, len(emissions))
        evidence = []
        for section in sections:
            evidence.extend(align_section(emissions, words, section, dictionary, torch, torchaudio))
    except ValueError as error:
        return result("unsupported", str(error))
    cues = []
    for sentence_index, original, start, end, score in evidence:
        if end > round(duration * 1000):
            return result("failed", "ctc_evidence_exceeds_audio")
        while len(cues) <= sentence_index:
            index = len(cues)
            cues.append({"id": index, "start_ms": start, "end_ms": end,
                         "text": request["sentences"][index], "words": []})
        cues[sentence_index]["end_ms"] = end
        cues[sentence_index]["words"].append({"start_ms": start, "end_ms": end,
                                             "text": original, "confidence": score})
    return result("aligned", subtitle={"lang": request["language"], "cues": cues})


if __name__ == "__main__":
    request_path = Path(sys.argv[1])
    scratch = request_path.with_suffix(".emissions")
    try:
        response = align(json.loads(request_path.read_text(encoding="utf-8")), scratch)
    except Exception:
        response = result("failed", "local_ctc_runtime_failed")
    finally:
        # Rust also cleans this known job-owned file after cancellation/kill.
        try:
            scratch.unlink(missing_ok=True)
        except OSError:
            pass
    sys.stdout.write(json.dumps(response, ensure_ascii=False, separators=(",", ":")))
