import sys
from latent_space import Client

with Client(sys.argv[1]) as game:
    pilot = game.pilot(0)
    if not game.can_control(0) or not pilot["docked"] or pilot["pending"] or pilot["paused"]:
        raise SystemExit("Expected an idle pilot at port")
    done = game.run(0, game.mining_trip(), 60000)
    if done["paused"]:
        raise SystemExit(done["failure"])
    print(done["credits"], done["ore"])
