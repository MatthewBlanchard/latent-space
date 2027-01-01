using System;

using var game = new LatentSpace(args[0]);
var p = game.Pilot(0);
if (!game.CanControl(0).GetBoolean() || !p.GetProperty("docked").GetBoolean() ||
    p.GetProperty("pending").GetInt32() != 0 || p.GetProperty("paused").GetBoolean())
    throw new Exception("Expected an idle pilot at port");
var done = game.Run(0, game.MiningTrip(), 60000);
if (done.GetProperty("paused").GetBoolean()) throw new Exception("Trip interrupted");
Console.WriteLine(done.GetProperty("credits").ToString() + " " + done.GetProperty("ore"));
