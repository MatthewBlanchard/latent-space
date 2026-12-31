using System;
using System.Text.Json;

using var game = new LatentSpace(args[0]);
var p = game.Pilot(0);
if (!game.CanControl(0).GetBoolean() || !p.GetProperty("docked").GetBoolean() ||
    p.GetProperty("pending").GetInt32() != 0 || p.GetProperty("paused").GetBoolean())
    throw new Exception("Expected an idle pilot at port");
var batch = game.PrepareBatch(0, game.MiningTrip());
var reply = game.QueueMany(new[] { batch })[0];
if (!reply.TryGetProperty("accepted", out var accepted)) throw new Exception(reply.ToString());
var done = game.WaitIdle(0, accepted.GetProperty("revision").GetInt64(), 60000);
if (done.GetProperty("paused").GetBoolean()) throw new Exception("Trip interrupted");
Console.WriteLine(done.GetProperty("credits").ToString() + " " + done.GetProperty("ore"));
