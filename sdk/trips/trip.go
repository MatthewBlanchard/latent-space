package main

import (
	"encoding/json"
	"fmt"
	"astraorba.local/sdk/astraorba"
	"os"
)

func must(value any, err error) any {
	if err != nil {
		panic(err)
	}
	return value
}

func main() {
	game, err := astraorba.Open(os.Args[1])
	if err != nil {
		panic(err)
	}
	defer game.Close()
	p := must(game.Pilot(0)).(map[string]any)
	if must(game.CanControl(0)) != true || p["docked"] != true || p["pending"] != json.Number("0") || p["paused"] != false {
		panic("Expected an idle pilot at port")
	}
	done := must(game.Run(0, must(game.MiningTrip()), 60000)).(map[string]any)
	if done["paused"] == true {
		panic("Trip interrupted")
	}
	fmt.Println(done["credits"], done["ore"])
}
