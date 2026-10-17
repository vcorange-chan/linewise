"""Model-free contracts for acoustic-anchor windowing, including four hours.
Run with the explicitly installed Python; no model import/download is needed.
"""
import importlib.util
import math
import pathlib
import unittest

source = pathlib.Path(__file__).resolve().parents[1] / "src" / "ctc_alignment.py"
spec = importlib.util.spec_from_file_location("ctc_alignment", source)
ctc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ctc)


class WindowContracts(unittest.TestCase):
    def test_repeated_words_and_changed_ctc_word_boundaries_advance_from_the_start(self):
        target = "HELLO THIS IS A LOCAL AUDIO TEST WE KEEP EVERY WORD ON THE SAME TIMELINE".split()
        recognized = "HELLO THIS IS A LOCAL AUDIOTEST WE KEEP EVERY WORD ON THE SAME TIME LINE".split()
        words = [(i // 15, word, word) for i, word in enumerate(target * 22)]
        evidence = [(word, i * 22, (i + 1) * 22, .99)
                    for i, word in enumerate(recognized * 22)]
        sections = ctc.partition(words, evidence, len(evidence) * 22)
        self.assertGreaterEqual(sections[0][1], 90)
        self.assertLessEqual(sections[0][1], 130)
        self.assertEqual(sections[-1][1], 330)
        self.assertTrue(all(before[1] == after[0] for before, after in zip(sections, sections[1:])))

    def test_resampled_window_centres_have_no_gap_or_duplicate_at_seams(self):
        rate, total = 22050, 149135 * 22
        centres = []
        for start in range(0, total, 20 * rate):
            end = min(start + 20 * rate, total)
            left, right = max(0, start - rate), min(total, end + rate)
            samples = math.ceil((right - left) * ctc.RATE / rate)
            count = (samples - ctc.RECEPTIVE) // ctc.STRIDE + 1
            for i in range(count):
                centre = left * ctc.RATE / rate + ctc.RECEPTIVE / 2 + ctc.STRIDE * i
                if start * ctc.RATE / rate <= centre < end * ctc.RATE / rate:
                    centres.append(centre)
        self.assertTrue(all(b - a == ctc.STRIDE for a, b in zip(centres, centres[1:])))
        self.assertEqual(len(centres), (math.ceil(total * ctc.RATE / rate) - ctc.RECEPTIVE) // ctc.STRIDE + 1)

    def test_four_hour_schedule_covers_every_original_word_and_frame(self):
        # Artificial evidence tests scheduling only, not model accuracy.
        count, frames = 24000, 14400 * 50
        words = [(0, f"word-{i}", f"WORD-{i}") for i in range(count)]
        recognized = [(word[2], i * 30, (i + 1) * 30, .99)
                      for i, word in enumerate(words)]
        sections = ctc.partition(words, recognized, frames)
        self.assertGreater(len(sections), 250)
        self.assertEqual(sections[0][:1], (0,))
        self.assertEqual(sections[0][2], 0)
        self.assertEqual(sections[-1][1], count)
        self.assertEqual(sections[-1][3], frames)
        for before, after in zip(sections, sections[1:]):
            self.assertEqual(before[1], after[0])
            self.assertEqual(before[3], after[2])
        self.assertTrue(all(0 < b - a <= ctc.MAX_SECTION_FRAMES
                            for _, _, a, b in sections))

    def test_no_acoustic_anchor_and_low_confidence_never_allocate_uniform_time(self):
        words = [(0, "hello", "HELLO")] * 100
        for recognized in ([], [("HELLO", i * 40, (i + 1) * 40, .2)
                                for i in range(100)]):
            with self.assertRaisesRegex(ValueError, "anchor_unavailable"):
                ctc.partition(words, recognized, 7000)

    def test_original_sentence_slices_are_not_normalized_or_rewritten(self):
        sentences = ["  Hello!\r\n", "Don’t change it."]
        words = ctc.original_words(sentences)
        self.assertEqual(words[1], (1, "Don’t", "DON'T"))
        self.assertEqual(sentences, ["  Hello!\r\n", "Don’t change it."])
        for unsupported in (["中文正文"], ["a 42 test"]):
            with self.assertRaisesRegex(ValueError, "characters_not_in_installed_model"):
                ctc.original_words(unsupported)


if __name__ == "__main__":
    unittest.main()
