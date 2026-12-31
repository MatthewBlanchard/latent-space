import json
import os
from pathlib import Path
from subprocess import PIPE, Popen


class Client:
    def __init__(self, target):
        root = Path(os.getenv("XDG_DATA_HOME", ""))
        if not root.is_absolute():
            root = Path(os.getenv("HOME", "")) / ".local/share"
        link = root / "latent-space/sdk-v1"
        found = link.is_absolute() and link.is_symlink() and os.access(link, os.X_OK)
        client = os.getenv("LATENT_CLIENT") or (link if found else "LatentSpace")
        self.process = Popen([client, "--sdk", target], stdin=PIPE, stdout=PIPE)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def close(self):
        self.process.stdin.close()
        self.process.stdout.close()
        self.process.wait()

    def call(self, method, *args):
        p = self.process
        request = json.dumps(dict(method=method, args=args), allow_nan=False)
        p.stdin.write(request.encode() + b"\n")
        p.stdin.flush()
        line = p.stdout.readline()
        if not line:
            raise ConnectionError("SDK session closed")
        reply = json.loads(line)
        if "error" in reply:
            raise RuntimeError(reply["error"])
        return reply["result"]
