# /// script
# requires-python = ">=3.10"
# dependencies = ["mcp==1.30.0"]
# ///
"""uv run --script tests/assistant.py [path to Linux desktop binary]"""
import asyncio
import json
import os
import subprocess
import sys
import tempfile
import zipfile
from contextlib import ExitStack
from pathlib import Path
from urllib.parse import urlsplit
from urllib.request import Request, urlopen

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


async def check(root, binary):
    subprocess.run([binary, "--export-sdk"], cwd=root, check=True)
    with zipfile.ZipFile(root / "astraorba-sdk.zip") as archive:
        archive.extractall(root)
    params = StdioServerParameters(
        command="uv", args=["run", "--script", str(root / "assistant.py")],
        env={**os.environ, "LATENT_CLIENT": str(binary), "LATENT_TOKEN": "invalid",
             "XDG_DATA_HOME": str(root), "TMPDIR": str(root)},
    )
    async with stdio_client(params) as streams, ClientSession(*streams) as client:
        await client.initialize()

        async def call(name, **args):
            reply = await client.call_tool(name, args)
            assert not reply.isError, reply
            return reply.structuredContent

        tools = (await client.list_tools()).tools
        assert {t.name for t in tools if t.annotations and t.annotations.readOnlyHint} == {
            "fleet", "inspect_pilot", "plan_route", "wait_for_pilot", "ore_demand"
        }
        assert not list(root.glob("astraorba-practice-*"))
        fleet = await call("fleet")
        assert fleet["world"] == "temporary practice"
        assert fleet["viewer"].startswith("http://127.0.0.1:")
        assert fleet["pilots"][0]["controllable"]
        assert (await call("plan_route", origin=0, destination=10))["route"]
        assert (await call("ore_demand"))["bids"]
        before = await call("inspect_pilot")
        orders = dict(pilot=0, revision=before["queue"]["revision"],
                      steps=["Undock", "Field", "Gather", "Port", "Dock", "Sell"])
        accepted = await call("give_orders", **orders)
        assert (await client.call_tool("give_orders", orders)).isError
        done = await call("wait_for_pilot", pilot=0, revision=accepted["revision"])
        assert done["docked"] and not done["pending"] and not done["paused"]
        assert done["credits"] == 2000 and done["ore"] == 0
        assert (await client.call_tool("give_orders", orders)).isError
    assert not list(root.glob("astraorba-practice-*"))

    # Real desktop grants use live /proc paths. Resolving the symlink loses the handle.
    env = {**params.env, "AGENTIC_DB": str(root / "shared.sqlite"), "AGENTIC_PORT": "0"}
    env.pop("LATENT_TOKEN")
    env.pop("LATENT_WS", None)
    keys = json.loads(subprocess.check_output([binary, "create-shared", "a", "b"], env=env))
    with ExitStack() as children:
        def launch(action, settings):
            child = children.enter_context(subprocess.Popen(
                [binary, action], env=settings, stderr=subprocess.PIPE, text=True, cwd=root
            ))
            children.callback(child.terminate)
            line = child.stderr.readline().split()
            assert line[0] == "AstraOrba", line
            return line[2] if line[1] == "session" else line[1]

        sandbox = launch("--headless", dict(env, AGENTIC_DB=str(root / "sandbox.sqlite")))
        saved = params.model_copy(update={"args": [*params.args, "--sandbox"]})
        async with stdio_client(saved) as streams, ClientSession(*streams) as client:
            await client.initialize()
            fleet = await call("fleet")
            assert fleet["world"] == "saved sandbox"
            assert fleet["viewer"] == sandbox.replace("ws://", "http://").removesuffix("ws")
            assert (await call("inspect_pilot"))["ship"]["credits"] == 0

        url = launch("serve", env)
        path = launch("--headless", dict(env, LATENT_WS=url, LATENT_TOKEN=keys["a"]))
        viewer = urlsplit(json.loads(Path(path).read_text())["viewer"])
        for scope in ("observe", "org"):
            request = Request(f"http://{viewer.netloc}/access",
                              data=json.dumps(dict(name=scope, scope=dict(mode=scope))).encode(),
                              headers={"Authorization": "Bearer " + viewer.fragment.split(":")[1],
                                       "Content-Type": "application/json"})
            with urlopen(request, timeout=5) as response:
                grant = json.load(response)[-1]
            shared = params.model_copy(update={"args": [*params.args, "--session", grant["path"]]})
            async with stdio_client(shared) as streams, ClientSession(*streams) as client:
                await client.initialize()
                fleet = await call("fleet")
                assert fleet["world"] == "shared" and fleet["viewer"] is None
                assert fleet["pilots"][0]["controllable"] == (scope == "org")
                revision = (await call("inspect_pilot"))["queue"]["revision"]
                reply = await client.call_tool("give_orders", dict(pilot=0, revision=revision,
                                                                    steps=["Undock"]))
                assert reply.isError == (scope == "observe")


with tempfile.TemporaryDirectory(prefix="chat test ") as folder:
    exe = Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug/astraorba")
    asyncio.run(check(Path(folder), exe.resolve()))
