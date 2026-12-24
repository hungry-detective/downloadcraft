"""Starts yt-dlp on a phone: python phone_ytdlp.py <yt-dlp file> <its arguments>

Run by src/engine/phone_ytdlp.rs, which sets:
  DC_LIBS   where Python's compiled modules are (libpy_<module>.so): Android
            loads compiled code only from the app's own library folder
  DC_WORK   a folder for yt-dlp unpacked (from its zip it would be compiled
            anew at every start)
  DC_JS     "<port> <key>": the app, which runs YouTube's JavaScript in the
            phone's web view (there is no Deno or Node on a phone)
"""
import os
import sys

LIBS = os.environ.get("DC_LIBS", "")


class CompiledModules:
    @staticmethod
    def find_spec(name, path=None, target=None):
        file = f"{LIBS}/libpy_{name.rpartition('.')[2]}.so"
        if path is not None or not os.path.isfile(file):
            return None
        from importlib.machinery import ExtensionFileLoader, ModuleSpec
        spec = ModuleSpec(name, ExtensionFileLoader(name, file), origin=file)
        spec.has_location = True
        return spec


if LIBS:
    sys.meta_path.append(CompiledModules)


def unpacked(file):
    """yt-dlp's folder, made once for each version of the file."""
    import hashlib
    import shutil
    import time
    import zipfile
    work = os.environ["DC_WORK"]
    with open(file, "rb") as f:
        to = os.path.join(work, "yt-dlp-" + hashlib.sha256(f.read()).hexdigest()[:16])
    if not os.path.isdir(to):
        half = f"{to}.{os.getpid()}"
        with zipfile.ZipFile(file) as z:
            z.extractall(half)
        try:
            os.rename(half, to)
        except OSError:  # another start was quicker
            shutil.rmtree(half, ignore_errors=True)
        # Older versions, once nothing can still be running them.
        for old in os.listdir(work):
            at = os.path.join(work, old)
            if old.startswith("yt-dlp-") and at != to and time.time() - os.path.getmtime(at) > 2 * 86400:
                shutil.rmtree(at, ignore_errors=True)
    return to


def run_js(program):
    import socket
    port, key = os.environ["DC_JS"].split()
    data = program.encode()
    with socket.create_connection(("127.0.0.1", int(port)), timeout=120) as s:
        s.sendall(f"{key} {len(data)}\n".encode() + data)
        answer = b"".join(iter(lambda: s.recv(65536), b""))
    if not answer.startswith(b"ok "):
        raise RuntimeError(answer.decode("utf-8", "replace") or "no answer")
    return answer[3:].decode()


def add_js_runner():
    from yt_dlp.extractor.youtube.jsc._builtin.ejs import EJSBaseJCP
    from yt_dlp.extractor.youtube.jsc.provider import JsChallengeProviderError, register_preference, register_provider
    from yt_dlp.extractor.youtube.pot._provider import BuiltinIEContentProvider

    @register_provider
    class PhoneJCP(EJSBaseJCP, BuiltinIEContentProvider):
        PROVIDER_NAME = "phone"
        JS_RUNTIME_NAME = "phone"

        def is_available(self, /):
            return self._available

        def _run_js_runtime(self, stdin, /):
            try:
                return run_js(stdin)
            except Exception as e:
                raise JsChallengeProviderError(f"the phone could not run it: {e}")

    register_preference(PhoneJCP)(lambda provider, requests: 2000)


def main():
    file = sys.argv[1]
    sys.argv = [file, *sys.argv[2:]]
    sys.path[0] = unpacked(file)
    import yt_dlp
    if os.environ.get("DC_JS"):
        try:
            add_js_runner()
        except Exception as e:  # a yt-dlp made differently: the rest still works
            print(f"WARNING: no JavaScript for YouTube: {e!r}", file=sys.stderr)
    yt_dlp.main()


if __name__ == "__main__":
    main()
