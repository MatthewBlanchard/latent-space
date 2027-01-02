"""Check draft hull architecture and factory budgets without loading a world."""
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
rules = json.loads((ROOT / "docs/fitting.example.json").read_text())
ships = {s["id"]: s for s in json.loads((ROOT / "data/ships.json").read_text())}
items = {i["id"] for i in json.loads((ROOT / "data/items.json").read_text())}


def check(key, hull, fit):
    stats = ships.get(key, {}) | hull | hull["base"]
    for field in ("mass_t", "speed", "fuel_efficiency", "fuel_capacity", "gather_ms"):
        assert stats[field] > 0, (key, field)
    cargo = stats["cargo_volume"]
    for hold in hull.get("restricted_holds", []):
        assert hold["volume"] > 0 and set(hold["items"]) <= items
        cargo -= hold["volume"]
    assert cargo >= 0, key
    slots = hull["slots"]
    assert fit.keys() <= slots.keys(), key
    remaining = {k: stats.get(k, 0) for k in ("grid", "cpu", "cooling")}
    for name, slot in slots.items():
        assert slot["service"] in rules["services"]
        assert name in fit or not slot.get("required"), (key, name)
        if name not in fit:
            continue
        part = rules["modules"][fit[name]]
        assert part["type"] in slot["accept"] and part["size"] <= slot["size"], (key, name)
        for field, sign in (("supply", 1), ("draw", -1)):
            for resource, amount in part.get(field, {}).items():
                remaining[resource] += sign * amount
    assert min(remaining.values()) >= 0, (key, remaining)
    return remaining


if __name__ == "__main__":
    assert ships.keys() <= rules["hulls"].keys()
    for key, hull in rules["hulls"].items():
        print(key, "factory headroom", check(key, hull, hull["factory_fit"]))

    for key, changes, legal in [
        ("kestrel", {"nose": "laser"}, True),
        ("burrower", {"head": "bulk"}, False),
        ("longhaul", {"bay": "tanker", "system": "shield"}, True),
        ("atlas", {"bay": "tanker"}, False),
        ("atlas", {"bay": "rack"}, True),
        ("excavator", {"head": "bulk"}, False),
        ("foreman", {"system": "shield"}, False),
        ("foreman", {"core": "hot_core"}, False),
        ("foreman", {"starboard": "precision", "system": "shield", "bay": "rack"}, True),
        ("ward", {"port": "bulk"}, False),
        ("ward", {"bay": "plate_kit"}, False),
        ("ward", {"system": "interceptor_drive"}, True),
    ]:
        hull = rules["hulls"][key]
        try:
            check(key, hull, hull["factory_fit"] | changes)
        except AssertionError:
            if legal:
                raise
        else:
            assert legal, (key, changes)
