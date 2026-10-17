"""Offline English CTC forced alignment using installed TorchAudio 2.7.

No ASR transcript is used. Original sentence strings are returned byte-for-byte
after Unicode JSON decoding. Weights are loaded only from the explicit path.
"""
import array
import json
import re
import sys
import wave
from pathlib import Path
sys.stdout.reconfigure(encoding="utf-8")


def result(status, reason=None, subtitle=None):
    return {"status": status, "subtitle": subtitle, "reason": reason}


def align(request):
    if request["language"].split("-")[0] != "en":
        return result("unsupported", "language_not_installed")
    model_path = Path(request["model_path"])
    if not model_path.is_file():
        return result("unsupported", "model_not_installed")
    sentences = request["sentences"]
    words = []
    for sentence_index, sentence in enumerate(sentences):
        found = list(re.finditer(r"[\w]+(?:['’][\w]+)*", sentence, re.UNICODE))
        if not found:
            return result("unsupported", "segment_has_no_alignable_words")
        for match in found:
            original = match.group()
            normalized = original.replace("’", "'").upper()
            if not all(char in "ABCDEFGHIJKLMNOPQRSTUVWXYZ'" for char in normalized):
                return result("unsupported", "characters_not_in_installed_model")
            words.append((sentence_index, original, normalized))

    with wave.open(request["audio_path"], "rb") as source:
        rate = source.getframerate()
        channels = source.getnchannels()
        frames = source.getnframes()
        duration = frames / rate
        # Bound the attention/trellis working set rather than risking an OOM.
        # Longer TXT falls back to a real reading draft, never guessed timing.
        if duration <= 0 or duration > 120:
            return result("unsupported", "audio_exceeds_installed_ctc_window")
        if source.getsampwidth() != 2:
            return result("unsupported", "pcm_sample_format_not_supported")
        pcm = array.array("h", source.readframes(frames))
    if sys.byteorder != "little":
        pcm.byteswap()

    import torch
    import torchaudio

    labels = torchaudio.pipelines.WAV2VEC2_ASR_BASE_960H.get_labels()
    dictionary = {label: index for index, label in enumerate(labels)}
    target = []
    lengths = []
    for _, _, text in words:
        if target:
            target.append(dictionary["|"])
        target.extend(dictionary[char] for char in text)
        lengths.append(len(text))
    model = torchaudio.models.wav2vec2_base(aux_num_out=len(labels))
    state = torch.load(model_path, map_location="cpu", weights_only=True)
    # Official fairseq checkpoint includes three special vocabulary rows.
    # TorchAudio's WAV2VEC2_ASR_BASE_960H bundle removes axes 1, 2, 3.
    if state["aux.weight"].shape[0] != 32:
        return result("unsupported", "incompatible_ctc_model_vocabulary")
    keep = [0] + list(range(4, 32))
    state["aux.weight"] = state["aux.weight"][keep]
    state["aux.bias"] = state["aux.bias"][keep]
    model.load_state_dict(state)
    model.eval()
    waveform = torch.tensor(pcm, dtype=torch.float32).reshape(-1, channels).mean(1) / 32768
    if rate != 16000:
        waveform = torchaudio.functional.resample(waveform, rate, 16000)
    with torch.inference_mode():
        emission, _ = model(waveform.unsqueeze(0))
        log_probs = emission.log_softmax(-1)
        if log_probs.size(1) * len(target) > 100_000_000:
            return result("unsupported", "alignment_working_set_exceeds_limit")
        aligned, scores = torchaudio.functional.forced_align(
            log_probs, torch.tensor([target], dtype=torch.int32), blank=0
        )
        spans = torchaudio.functional.merge_tokens(aligned[0], scores[0].exp(), blank=0)
    if len(spans) != len(target):
        return result("failed", "ctc_target_coverage_mismatch")
    ratio_ms = duration * 1000 / log_probs.size(1)
    cues = []
    token_offset = 0
    for word_index, (sentence_index, original, _) in enumerate(words):
        if word_index:
            token_offset += 1  # word separator has its own CTC evidence
        count = lengths[word_index]
        chars = spans[token_offset : token_offset + count]
        token_offset += count
        start = round(chars[0].start * ratio_ms)
        end = round(chars[-1].end * ratio_ms)
        score = sum(float(char.score) * (char.end - char.start) for char in chars)
        score /= sum(char.end - char.start for char in chars)
        if start >= end or not 0 <= score <= 1:
            return result("failed", "invalid_ctc_word_evidence")
        if score < 0.5:
            return result("failed", "ctc_evidence_below_threshold")
        while len(cues) <= sentence_index:
            index = len(cues)
            cues.append({"id": index, "start_ms": start, "end_ms": end,
                         "text": sentences[index], "words": []})
        cues[sentence_index]["end_ms"] = end
        cues[sentence_index]["words"].append({"start_ms": start, "end_ms": end,
                                             "text": original, "confidence": score})
    return result("aligned", subtitle={"lang": request["language"], "cues": cues})


if __name__ == "__main__":
    try:
        request = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
        response = align(request)
    except Exception:
        response = result("failed", "local_ctc_runtime_failed")
    sys.stdout.write(json.dumps(response, ensure_ascii=False, separators=(",", ":")))
