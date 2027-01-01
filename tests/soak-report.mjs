// Usage: node tests/soak-report.mjs target/soak.jsonl
import assert from "node:assert/strict";
import { fleetReplies } from "./soak-latency.mjs";
import { readFileSync } from "node:fs";

// Live measurements only: node tests/soak-report.mjs target/soak.jsonl --progress [first-wave]
const [, , path, mode, first, ...extra] = process.argv;
const progress = mode === "--progress";
assert.ok(!extra.length && (mode === undefined || progress), "invalid report arguments");
const from = Number(first ?? 1);
assert.ok(Number.isSafeInteger(from) && from > 0, "invalid first wave");
const raw = readFileSync(path ?? 0, "utf8");
// A running process may still be writing the last line.
const complete = progress ? raw.slice(0, raw.lastIndexOf("\n") + 1) : raw;
assert.ok(complete.trim(), "no run header yet, setup may still be in progress");
const lines = complete.trim().split("\n").map(line => JSON.parse(line));
const start = lines.shift();
const historyWaves = start.historyWaves ?? 0;
const storedAt = start.storedAt ?? 0;
assert.ok(Number.isSafeInteger(storedAt) && storedAt >= 0 && storedAt < start.orgs);
const opening = {
  extraStationAccounts: storedAt * start.pilots,
  openMs: start.openMs,
  syncBytes: start.syncBytes,
  initialBytes: start.initialBytes,
};
assert.ok(Number.isSafeInteger(historyWaves) && historyWaves >= 0);
const end = !progress || lines.at(-1)?.verifiedAfterRestart === true ? lines.pop() : undefined;
if (!progress) {
  assert.equal(end?.verifiedAfterRestart, true, "incomplete run or restart audit failed");
  assert.equal(end.waves, lines.length);
  assert.ok(Number.isSafeInteger(end.expiredReceipts ?? 0) && (end.expiredReceipts ?? 0) >= 0);
  assert.equal(end.receipts + (end.expiredReceipts ?? 0), start.pilots * (historyWaves + lines.length));
  assert.ok(end.elapsed >= start.hours * 3600);
}
assert.equal(start.rate, 1, "accelerated runs are for correctness only");
assert.ok(lines.length >= from, "no completed waves in range");
assert.equal(start.subscribers, start.orgs);
assert.equal(start.pilots, 100 * start.orgs);
const { miner, patrol, buyer, seller } = start.roles;
assert.equal(miner + patrol + buyer + seller, start.pilots);
assert.equal(buyer, seller);
const expected = {
  Gather: 4 * miner,
  Deposit: 2 * miner,
  Limit: 4 * (buyer + seller),
  Build: 4 * (buyer + seller),
  WaitForIndustry: 4 * (buyer + seller),
  Target: 2 * patrol,
  weapon: patrol,
  RepairHull: patrol,
  Jump: 2 * patrol,
  Refuel: miner + patrol,
  Dock: 4 * miner + 3 * patrol,
  Undock: 4 * miner + 3 * patrol,
  Fly: 6 * miner + 5 * patrol,
};
const worst = {};
let maxAdmission = 0,
  peakBacklog = 0;
for (const [i, w] of lines.entries()) {
  assert.equal(w.wave, i + 1);
  if (!progress) {
    assert.equal(w.backlog, 0);
    assert.deepEqual(Object.keys(w.activity).sort(), Object.keys(end.counters).sort());
  }
  assert.deepEqual(
    Object.keys(w.activity).sort(),
    Object.keys(expected).sort(),
  );
  assert.ok(Number.isInteger(w.backlog) && w.backlog >= 0);
  for (const [name, v] of Object.entries(w.activity))
    assert.equal(v.count, expected[name], name);
  if (w.retainedReceipts !== undefined) {
    assert.ok(Number.isSafeInteger(w.retainedReceipts));
    assert.ok(w.retainedReceipts >= 0 && w.retainedReceipts <= (historyWaves + w.wave) * start.pilots);
  }
  if (w.wave < from) continue;
  peakBacklog = Math.max(peakBacklog, w.backlog);
  maxAdmission = Math.max(maxAdmission, w.receiptMs[1]);
  for (const [name, v] of Object.entries(w.activity)) {
    const a = (worst[name] ??= { count: 0, p95: 0, p99: 0, max: 0 });
    a.count += v.count;
    a.p95 = Math.max(a.p95, v.dueToSdkUpperMs[1]);
    a.p99 = Math.max(a.p99, v.dueToSdkUpperMs[2]);
    a.max = Math.max(a.max, v.dueToSdkUpperMs[3]);
  }
}
if (progress) {
  const waves = lines.slice(from - 1);
  const total = key => waves.reduce((sum, w) => {
    assert.ok(Number.isFinite(w[key]), key);
    return sum + w[key];
  }, 0);
  const seconds = total("wall");
  assert.ok(seconds > 0);
  const writes = total("written");
  const maximum = (key, index) => Math.max(...waves.map(w => {
    const value = index === undefined ? w[key] : w[key]?.[index];
    assert.ok(Number.isFinite(value), key);
    return value;
  }));
  for (const v of Object.values(worst)) v.perSecond = +(v.count / seconds).toFixed(2);
  console.log(JSON.stringify({
    scope: "Completed waves only. Excludes setup, between-wave costs and restart audit.",
    verifiedAfterRestart: false,
    historyWaves, opening,
    pilots: start.pilots, subscribers: start.subscribers,
    firstWave: from, lastWave: lines.length, activeSeconds: seconds,
    fleetReplies: fleetReplies(waves, start.orgs),
    worstWaveReceiptP95Ms: maximum("receiptMs", 1),
    worstWaveReceiptP99Ms: maximum("receiptMs", 2),
    wavesAtOrOver50Ms: waves.filter(w => w.receiptMs[1] >= 50).map(w => w.wave),
    worstWaveToWriterUpperP95Ms: maximum("toWriterUpperMs", 1),
    worstWaveFromWriterUpperP95Ms: maximum("fromWriterUpperMs", 1),
    peakEndOfWaveBatches: peakBacklog,
    retainedReceipts: waves.at(-1).retainedReceipts,
    peakRetainedReceipts: waves.every(w => w.retainedReceipts !== undefined)
      ? maximum("retainedReceipts") : undefined,
    cpuSeconds: total("cpu"), processWrites: writes,
    writeSyscallBytes: waves.every(w => w.writeChars !== undefined) ? total("writeChars") : undefined,
    projectedProcessWritesTB30Days: writes > 0 ? writes * 2592000 / seconds / 1e12 : null,
    dbPlusWalGrowth: total("growth"), inbound: total("inbound"), outbound: total("outbound"),
    maxClockUncertaintyMs: maximum("clockUncertaintyMs"),
    runPeakMiB: maximum("peakMiB"),
    worstWaveDueToSdkUpperMs: worst,
  }, null, 2));
} else {
  finalReport();
}

function finalReport() {
  for (const [k, v] of Object.entries(worst)) {
    assert.equal(v.count, end.counters[k]);
    v.perSecond = +(v.count / end.elapsed).toFixed(2);
  }
  // Include verification traffic between waves and after the final wave.
  // Older reports have aggregate counters only.
  let outboundByType;
  if (end.tail) {
    outboundByType = {};
    for (const part of [...lines.flatMap(w => [w.between, w.traffic]), end.tail]) {
      for (const [key, n] of Object.entries(part.bytes))
        outboundByType[key] = (outboundByType[key] ?? 0) + n;
    }
    assert.equal(Object.values(outboundByType).reduce((a,b) => a+b, 0), end.outbound);
  }
  const monthly = (bytes) => (bytes * (30 * 86400)) / end.elapsed;
  // Older builds kept receipts permanently. Current ones report measured
  // live pages including both plan indexes, without extrapolating them.
  const receiptBytes = end.pages.receipts + (end.pages.receipt_plans ?? 0)
    + (end.pages.receipt_plan_users ?? 0) + (end.pages.queued_plan_users ?? 0);
  const bytesPerOrder = receiptBytes / end.receipts;
  const durationMet = !historyWaves && end.elapsed >= 86400 && start.pilots === 10000;
  // Keep measured TLS/TCP payload separate from modeled WAN packetization.
  // Budget an extra segment per 1448 data bytes beyond observed loopback segments.
  const net = end.network;
  let transport;
  if (net) {
    assert.equal(net.payload, end.outbound);
    assert.ok(net.bytes >= net.payload && net.segments > 0);
    const segments = net.segments + Math.ceil(net.bytes / 1448);
    transport = {
      tcpPayloadGB: +(monthly(net.bytes) / 1e9).toFixed(2),
      estimatedIpv4GB: +(monthly(net.bytes + 52 * segments) / 1e9).toFixed(2),
    };
  }
  const report = {
    historyWaves, opening,
    pilots: start.pilots,
    subscribers: start.subscribers,
    waves: end.waves,
    elapsed: end.elapsed,
    durationAndFleetSizeMet: durationMet,
    fleetReplies: fleetReplies(lines, start.orgs),
    worstWaveReceiptP95Ms: maxAdmission,
    allWavesUnder50Ms: maxAdmission < 50,
    wavesAtOrOver50Ms: lines.filter(w => w.receiptMs[1] >= 50).length,
    ...(lines.every(w => w.toWriterUpperMs && w.fromWriterUpperMs) ? {
      worstWaveToWriterUpperP95Ms: Math.max(...lines.map(w => w.toWriterUpperMs[1])),
      worstWaveFromWriterUpperP95Ms: Math.max(...lines.map(w => w.fromWriterUpperMs[1])),
    } : {}),
    worstWaveDueToSdkUpperMs: worst,
    peakPending: end.peak,
    peakEndOfWaveBatches: peakBacklog,
    cpuSeconds: end.cpu,
    controllerCpuSeconds: end.controllerCpu,
    admissionControllerCpuSeconds: lines.every(w => w.admissionCpu !== undefined)
      ? lines.map(w => w.admissionCpu) : undefined,
    peakMiB: end.peakMiB,
    processWrites: end.written,
    // Keep this one-off cost out of steady-state per-month projections.
    ...(end.finalCheckpoint && {
      restartWrites: end.restartWrites,
      finalCheckpoint: end.finalCheckpoint,
      processWritesWithRestartAndCheckpoint:
        end.written + end.restartWrites.written + end.finalCheckpoint.written,
    }),
    writeSyscallBytes: end.writeChars,
    dbPlusWalGrowth: end.growth,
    retainedPagesBytes: end.pages,
    receipts: { retained: end.receipts, expired: end.expiredReceipts ?? 0, bytes: receiptBytes },
    pilotLayout: end.pilotLayout,
    inbound: end.inbound,
    outbound: end.outbound,
    outboundByType,
    network: net,
    projection30Days: {
      ...transport,
      payloadGB: +(monthly(end.outbound) / 1e9).toFixed(2),
      receiptStorageGB: end.expiredReceipts !== undefined ? null : +(monthly(bytesPerOrder * start.pilots * end.waves) / 1e9).toFixed(2),
      // tmpfs reports zero physical writes even under a heavy SQLite workload.
      processWritesGB: end.written > 0 ? +(monthly(end.written) / 1e9).toFixed(2) : null,
      assumptions:
        "Constant measured rates. Bounded receipts use measured page counts only. Event history is capped. Other tables, WAL, maintenance, backup space and initial sync are excluded. " +
        (net ? "TCP payload includes framing and TLS. IPv4 budget assumes 1500 MTU and 52 header bytes per segment." : "Payload excludes framing and TLS."),
    },
  };
  console.log(JSON.stringify(report, null, 2));
}
