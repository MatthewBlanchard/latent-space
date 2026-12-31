import sys
from latent_space import Client

with Client(sys.argv[1]) as game:
    pilot = game.pilot(0)
    if not game.can_control(0) or not pilot["docked"] or pilot["pending"] or pilot["paused"]:
        raise SystemExit("Expected an idle pilot at port")
    batch = game.prepare_batch(0, game.mining_trip())
    reply = game.queue_many([batch])[0]
    if "accepted" not in reply:
        raise SystemExit(reply)
    done = game.wait_idle(0, reply["accepted"]["revision"], 60000)
    if done["paused"]:
        raise SystemExit(done["failure"])
    print(done["credits"], done["ore"])
