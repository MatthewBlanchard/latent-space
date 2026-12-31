package main

import (
	"encoding/json"
	"fmt"
	"latent.local/sdk/latent"
	"os"
)

func must(value any, err error) any {
	if err != nil {
		panic(err)
	}
	return value
}

func main() {
	game, err := latent.Open(os.Args[1])
	if err != nil {
		panic(err)
	}
	defer game.Close()
	p := must(game.Pilot(0)).(map[string]any)
	if must(game.CanControl(0)) != true || p["docked"] != true || p["pending"] != json.Number("0") || p["paused"] != false {
		panic("Expected an idle pilot at port")
	}
	batch := must(game.PrepareBatch(0, must(game.MiningTrip())))
	reply := must(game.QueueMany([]any{batch})).([]any)[0].(map[string]any)
	accepted, ok := reply["accepted"].(map[string]any)
	if !ok {
		panic(fmt.Sprint(reply))
	}
	revision, err := accepted["revision"].(json.Number).Int64()
	if err != nil {
		panic(err)
	}
	done := must(game.WaitIdle(0, uint64(revision), 60000)).(map[string]any)
	if done["paused"] == true {
		panic("Trip interrupted")
	}
	fmt.Println(done["credits"], done["ore"])
}
