"""Protocol/numerical tests; fake model is injected ONLY in this test process.
This is not a real Whisper quality, memory or four-hour acceptance test.
"""
import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import sys
import tempfile
import types
import unittest
from unittest.mock import patch
import wave

import numpy as np

SOURCE = Path(__file__).resolve().parents[1] / "src" / "whisper_chunk_worker.py"
spec = importlib.util.spec_from_file_location("chunk_worker", SOURCE)
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class WorkerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.model_path = self.root / "local.pt"
        self.model_path.write_bytes(b"fixture model identity, no model loaded")
        self.pcm = self.root / "source.wav"
        with wave.open(str(self.pcm), "wb") as output:
            output.setnchannels(2)
            output.setsampwidth(2)
            output.setframerate(8000)
            output.writeframes(struct.pack("<hh", 1000, 3000) * 240000)
            output.writeframes(struct.pack("<hh", 8000, 12000) * 240000)
            output.writeframes(struct.pack("<hh", -2000, -4000) * 5)
        self.plan = dict(version=1, request_id="fixture", parent_task_id="a" * 64,
            parent_request_hash="b" * 64, source_pcm_hash="c" * 64, model_hash="d" * 64,
            engine_recipe_hash="e" * 64, language="en-US", sample_rate=8000,
            channels=2, total_frames=480005, chunk_frames=240000, context_policy="independent")
        self.key = {"request_id":"fixture", "generation":3}
        self.calls, self.loads = [], []

        def transcribe(audio, **options):
            self.calls.append((audio.copy(), options))
            return {"language":"en", "segments":[{"start":0,"end":len(audio)/16000,
                "text":"原文 hello", "words":[]}], "text":"原文 hello"}
        model = types.SimpleNamespace(transcribe=transcribe)

        def load_model(path, **options):
            self.loads.append((path, options))
            return model
        self.addCleanup(patch.stopall)
        patch.dict(sys.modules, {"torch":types.SimpleNamespace(set_num_threads=lambda _:None,
            set_num_interop_threads=lambda _:None), "whisper":types.SimpleNamespace(load_model=load_model)}).start()
        patch("importlib.metadata.version", return_value="test-version").start()
        patch("platform.python_version", return_value="test-python").start()
        patch("platform.machine", return_value="test-machine").start()
        patch("pathlib.Path.cwd", return_value=self.root).start()

    def load_frame(self, resume=0):
        return dict(version=1, execution=self.key, plan_id="plan", sequence=1, operation="load",
            body=dict(pcm_path=str(self.pcm), model_path=str(self.model_path), threads=2,
                packages=dict(whisper="test-version",torch="test-version",numpy="test-version"),
                python_version="test-python", python_machine="test-machine",
                plan=self.plan, resume_start_frame=resume))

    def next_frame(self, sequence, index):
        start = index * 240000
        return dict(version=1, execution=self.key, plan_id="plan", sequence=sequence, operation="next",
            body=dict(window=dict(index=index,start_frame=start,end_frame=min(start+240000,480005)),
                final_path=str(self.root / f"chunk-{index:06d}.json")))

    def test_one_load_resume_original_frames_relative_time_and_exact_v2_raw_hash(self):
        session = worker.Worker()
        self.addCleanup(lambda:session.source.close())
        session.dispatch(self.load_frame(240000))
        session.dispatch(self.next_frame(2,1))
        session.dispatch(self.next_frame(3,2))
        self.assertEqual(len(self.loads),1)
        self.assertEqual(len(self.calls),2)
        self.assertEqual(len(self.calls[0][0]),480000)
        self.assertTrue(np.allclose(self.calls[0][0],10000/32768))
        self.assertEqual(len(self.calls[1][0]),10)
        self.assertTrue(np.allclose(self.calls[1][0],-3000/32768))
        self.assertEqual(self.calls[0][1]["condition_on_previous_text"],False)
        self.assertEqual(self.calls[0][1]["fp16"],False)
        payload=(self.root/"chunk-000001.json").read_bytes()
        envelope=json.loads(payload)
        response=payload.split(b',"response":',1)[1][:-1]
        self.assertEqual(envelope["response_sha256"],hashlib.sha256(response).hexdigest())
        self.assertEqual(envelope["execution"],self.key)
        self.assertTrue(envelope["complete"])
        self.assertEqual(envelope["version"],2)
        self.assertEqual(envelope["response"]["language"],"en")
        self.assertEqual(envelope["response"]["segments"][0]["start"],0)
        self.assertFalse((self.root/"chunk-000000.json").exists())
        self.assertFalse((self.root/"chunk-000001.part").exists())

    def test_unauthorized_repeated_or_wrong_key_window_never_calls_model(self):
        session=worker.Worker(); session.dispatch(self.load_frame(240000))
        self.addCleanup(session.source.close)
        with self.assertRaises(ValueError):session.dispatch(self.next_frame(2,0))
        self.assertEqual(self.calls,[])
        frame=self.next_frame(3,1); frame["execution"]={"generation":999}
        with self.assertRaises(ValueError):session.dispatch(frame)
        self.assertEqual(self.calls,[])

    def test_existing_final_is_never_overwritten_or_inferred_again(self):
        session=worker.Worker(); session.dispatch(self.load_frame())
        self.addCleanup(session.source.close)
        final=self.root/"chunk-000000.json"; final.write_bytes(b"old complete raw")
        with self.assertRaises(ValueError):session.dispatch(self.next_frame(2,0))
        self.assertEqual(self.calls,[]); self.assertEqual(final.read_bytes(),b"old complete raw")

    def test_publication_failure_retains_part_and_original_final(self):
        final=self.root/"complete.json"; final.write_bytes(b"previous")
        with self.assertRaises(FileExistsError):worker.publish(final,b"new")
        self.assertEqual(final.read_bytes(),b"previous")
        self.assertEqual(final.with_suffix(".part").read_bytes(),b"new")

    def test_version_mismatch_does_not_load_model(self):
        session=worker.Worker(); frame=self.load_frame()
        frame["body"]["python_machine"]="other"
        with self.assertRaises(ValueError):session.dispatch(frame)
        self.assertEqual(self.loads,[])

    def test_duplicate_fields_unknown_keys_and_noninteger_window_rejected(self):
        with self.assertRaises(ValueError):json.loads('{"a":1,"a":2}',object_pairs_hook=worker.strict_object)
        session=worker.Worker(); frame=self.load_frame(); frame["stopped"]=True
        with self.assertRaises(ValueError):session.dispatch(frame)
        session=worker.Worker(); session.dispatch(self.load_frame())
        self.addCleanup(session.source.close)
        frame=self.next_frame(2,0); frame["body"]["window"]["index"]=False
        with self.assertRaises(ValueError):session.dispatch(frame)
        self.assertEqual(self.calls,[])

    def test_resampler_timebase_rounding_dc_and_antialias(self):
        for rate in (8000,16000,44100,48000,384000):
            length=rate//10
            output=worker.resample(np.full(length,0.25,dtype=np.float32),rate,np)
            self.assertEqual(len(output),1600)
            self.assertTrue(np.allclose(output,0.25,atol=1e-6))
        t=np.arange(48000//5,dtype=np.float64)/48000
        low=worker.resample(np.sin(2*np.pi*1000*t).astype(np.float32),48000,np)
        high=worker.resample(np.sin(2*np.pi*12000*t).astype(np.float32),48000,np)
        self.assertLess(np.sqrt(np.mean(high[100:-100]**2)),np.sqrt(np.mean(low[100:-100]**2))*0.01)


if __name__ == "__main__":unittest.main()
