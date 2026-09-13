#!/usr/bin/env python3
"""Project a bounded UTF-8 stream to an owner-private redacted log."""

import argparse
import codecs
import os
import pathlib
import re
import signal
import sys


READ_BYTES = 8 * 1024
REDACTION_OVERLAP = 256
HARD_MAX_BYTES = 1024 * 1024
REDACTION = "[REDACTED]"

SECRET = re.compile(
    r"(?i)(?:"
    r"(?P<url>[a-z][a-z0-9+.-]{0,31}://)[^/\s:@]+:[^/\s@]+@"
    r"|(?P<key>\b(?:token|secret|password|owner[_-]?token)(?:\s*[=:]\s*))\S+"
    r"|(?P<hex>\b[0-9a-f]{32}\b)"
    r")"
)


class ProjectionError(Exception):
    pass


def _replacement(match):
    if match.group("url") is not None:
        return match.group("url") + REDACTION + "@"
    if match.group("key") is not None:
        return match.group("key") + REDACTION
    return REDACTION


def _safe_prefix(text, final):
    if final:
        return len(text)
    cutoff = max(0, len(text) - REDACTION_OVERLAP)
    for match in SECRET.finditer(text):
        if match.start() < cutoff < match.end():
            cutoff = match.start()
            break
    return cutoff


def project_stream(source, output_path, max_bytes):
    if not isinstance(max_bytes, int) or max_bytes <= 0 or max_bytes > HARD_MAX_BYTES:
        raise ProjectionError("invalid byte limit")
    output_path = pathlib.Path(output_path)
    descriptor = None
    created = False
    try:
        descriptor = os.open(output_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        created = True
        decoder = codecs.getincrementaldecoder("utf-8")("strict")
        pending = ""
        input_bytes = 0
        output_bytes = 0
        while True:
            chunk = source.read(READ_BYTES)
            if not isinstance(chunk, bytes):
                raise ProjectionError("source must yield bytes")
            if not chunk:
                try:
                    pending += decoder.decode(b"", final=True)
                except UnicodeDecodeError as error:
                    raise ProjectionError("invalid UTF-8") from error
                final = True
            else:
                input_bytes += len(chunk)
                if input_bytes > max_bytes:
                    raise ProjectionError("input limit exceeded")
                try:
                    pending += decoder.decode(chunk, final=False)
                except UnicodeDecodeError as error:
                    raise ProjectionError("invalid UTF-8") from error
                final = False

            cutoff = _safe_prefix(pending, final)
            if not final and cutoff == 0 and len(pending.encode("utf-8")) > READ_BYTES + REDACTION_OVERLAP:
                raise ProjectionError("redaction token exceeds overlap")
            projected = SECRET.sub(_replacement, pending[:cutoff]).encode("utf-8")
            output_bytes += len(projected)
            if output_bytes > max_bytes:
                raise ProjectionError("output limit exceeded")
            if projected:
                os.write(descriptor, projected)
            pending = pending[cutoff:]
            if final:
                break
        os.fsync(descriptor)
        os.close(descriptor)
        descriptor = None
    except (OSError, ProjectionError) as error:
        if descriptor is not None:
            os.close(descriptor)
        if created:
            try:
                output_path.unlink()
            except FileNotFoundError:
                pass
        if isinstance(error, ProjectionError):
            raise
        raise ProjectionError("projection I/O failed") from error


def _parse_args(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", required=True)
    parser.add_argument("--max-bytes", required=True, type=int)
    return parser.parse_args(argv)


def main(argv=None):
    arguments = _parse_args(argv)

    def interrupted(_signal, _frame):
        raise ProjectionError("interrupted")

    previous = {}
    for name in ("SIGINT", "SIGTERM"):
        value = getattr(signal, name, None)
        if value is not None:
            previous[value] = signal.signal(value, interrupted)
    try:
        project_stream(sys.stdin.buffer, arguments.output, arguments.max_bytes)
        return 0
    except ProjectionError as error:
        print(f"streaming redaction failed: {error}", file=sys.stderr)
        return 2
    finally:
        for value, handler in previous.items():
            signal.signal(value, handler)


if __name__ == "__main__":
    raise SystemExit(main())
