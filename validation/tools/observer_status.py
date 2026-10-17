"""Best-effort diagnostic projection, never a business/dispatch receipt.

Windows readers may temporarily deny FILE_SHARE_DELETE. An observer must not
cancel real work just because replacing its optional status file failed. Durable
business inputs continue to use the caller's separate fail-closed writer.
"""
import json
import os
from pathlib import Path
import time
import uuid


def publish_status(path: Path, value, *, attempts: int = 20,
                   retry_seconds: float = 0.05, on_failure=None) -> bool:
    """Bounded retry; retain an unpublished immutable sibling if replace fails.

    False means the visible status may be stale. It never means that a model,
    process, task, input or response reached any business state. No task control
    is performed here. The unpublished sibling contains this observation only.
    """
    if attempts < 1 or retry_seconds < 0:
        raise ValueError('Invalid diagnostic publication retry budget')
    encoded = json.dumps(value, ensure_ascii=False, indent=2) + '\n'
    pending = path.with_name(f'{path.name}.{os.getpid()}-{uuid.uuid4().hex}.pending')
    try:
        with pending.open('x', encoding='utf-8', newline='\n') as stream:
            stream.write(encoded)
            stream.flush()
            os.fsync(stream.fileno())
        for index in range(attempts):
            try:
                os.replace(pending, path)
                return True
            except PermissionError:
                if index + 1 == attempts:
                    raise
                time.sleep(retry_seconds)
    except OSError as error:
        # Preserve the immutable pending bytes if they were created. Even a
        # logging failure must not convert optional observation IO into cancel.
        if on_failure is not None:
            try:
                on_failure(error, pending)
            except Exception:
                pass
        return False
