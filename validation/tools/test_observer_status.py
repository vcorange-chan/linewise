"""No model/API. The Windows cases hold real non-delete-shared file HANDLEs."""
from concurrent.futures import ThreadPoolExecutor
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from observer_status import publish_status


class ObserverStatusTests(unittest.TestCase):
    def test_normal_publication(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'status.json'
            self.assertTrue(publish_status(path, {'cursor': 4}))
            self.assertEqual(json.loads(path.read_text()), {'cursor': 4})
            self.assertEqual(list(path.parent.glob('*.pending')), [])

    def test_publication_failure_is_nonfatal_even_if_diagnostic_log_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'status.json'
            path.write_text('{"cursor":3}')
            def logger(error, pending):
                raise OSError('Simulated diagnostic log failure')
            with patch('observer_status.os.replace', side_effect=PermissionError(5, 'busy')) as replace:
                self.assertFalse(publish_status(path, {'cursor': 4}, attempts=2,
                                                retry_seconds=0, on_failure=logger))
                self.assertEqual(replace.call_count, 2)
            self.assertEqual(json.loads(path.read_text()), {'cursor': 3})
            pending = list(path.parent.glob('*.pending'))
            self.assertEqual(len(pending), 1)
            self.assertEqual(json.loads(pending[0].read_text()), {'cursor': 4})
            self.assertTrue(publish_status(path, {'cursor': 5}))
            self.assertEqual(json.loads(path.read_text()), {'cursor': 5})
            self.assertEqual(json.loads(pending[0].read_text()), {'cursor': 4})

    @unittest.skipUnless(os.name == 'nt', 'Real Windows file sharing control')
    def test_actual_windows_locked_target_retains_old_status_and_pending(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'status.json'
            path.write_text('{"cursor":3}')
            handle = locked_reader(path)
            failures = []
            try:
                self.assertFalse(publish_status(path, {'cursor': 4}, attempts=3,
                    retry_seconds=0, on_failure=lambda e, p: failures.append((e.winerror, p))))
                self.assertIn(failures[0][0], (5, 32))
                self.assertEqual(json.loads(path.read_text()), {'cursor': 3})
                self.assertEqual(json.loads(failures[0][1].read_text()), {'cursor': 4})
            finally:
                close_reader(handle)
            self.assertTrue(publish_status(path, {'cursor': 5}))

    @unittest.skipUnless(os.name == 'nt', 'Real Windows file sharing control')
    def test_actual_windows_reader_release_allows_same_publication_to_finish(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'status.json'
            path.write_text('{"cursor":3}')
            handle = locked_reader(path)
            with ThreadPoolExecutor(max_workers=1) as executor:
                future = executor.submit(publish_status, path, {'cursor': 4}, attempts=200,
                                         retry_seconds=0.005)
                try:
                    # The first blocked replace cannot be mistaken for success.
                    with self.assertRaises(TimeoutError):
                        future.result(timeout=0.05)
                    self.assertEqual(json.loads(path.read_text()), {'cursor': 3})
                finally:
                    close_reader(handle)
                self.assertTrue(future.result(timeout=2))
            self.assertEqual(json.loads(path.read_text()), {'cursor': 4})


def kernel():
    library = ctypes.WinDLL('kernel32', use_last_error=True)
    library.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD,
        wintypes.LPVOID, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    library.CreateFileW.restype = wintypes.HANDLE
    library.CloseHandle.argtypes = [wintypes.HANDLE]
    library.CloseHandle.restype = wintypes.BOOL
    return library


def locked_reader(path):
    # GENERIC_READ; FILE_SHARE_READ|WRITE, deliberately not FILE_SHARE_DELETE.
    handle = kernel().CreateFileW(str(path), 0x80000000, 3, None, 3, 0x80, None)
    if handle == wintypes.HANDLE(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    return handle


def close_reader(handle):
    if not kernel().CloseHandle(handle):
        raise ctypes.WinError(ctypes.get_last_error())


if __name__ == '__main__':
    unittest.main()
