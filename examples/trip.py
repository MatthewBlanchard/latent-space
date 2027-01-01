# /// script
# requires-python = ">=3.10"
# dependencies = ["websockets==15.0.1"]
# ///
from wire import encode, decode
import sys
import time
import secrets
from websockets.sync.client import connect

trip = ["Undock", {"Fly": "Field"}, "Gather", {"Fly": "Port"}, "Dock", "Sell"]
batch = {"pilot": 0, "request_id": f"{time.time_ns() // 1_000_000:012x}{secrets.token_hex(16)}", "actions": trip}
url = sys.argv[1] if len(sys.argv) > 1 else "ws://127.0.0.1:4317/ws"
with connect(url) as socket:
    socket.send(encode({"id": "2", "op": "queue", "batch": batch}))
    socket.send(encode({"id": "3", "op": "subscribe"}))
    while True:
        frame = decode(socket.recv())
        if frame["type"] == "error":
            raise RuntimeError(frame["message"])
        data = frame["data"]
        if frame.get("id") == "3":
            pilot = data["pilots"][0]
        elif frame["type"] == "event" and data.get("receipt", {}).get("pilot") == 0:
            print(data["receipt"]["action"], flush=True)
            pilot = data["pilot_state"]
        else:
            continue
        if pilot["paused"]:
            raise RuntimeError(f"Queue paused: {pilot}")
        if not pilot["pending"]:
            print(f"{pilot['credits']//100}.{pilot['credits']%100:02} credits, {pilot['ore']} ore aboard")
            break
