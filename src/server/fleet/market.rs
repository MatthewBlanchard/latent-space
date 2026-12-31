//! Market v1. Concatenable, self-contained records for replay at any version.
use super::*;
use std::collections::HashMap;

use agentic_space::wire::{number, string};

// A zero introduces the next dictionary item. Positive references are 1-based.
fn item<'a>(out: &mut Vec<u8>, items: &mut HashMap<&'a str, u64>, name: &'a str) {
    if let Some(id) = items.get(name) {
        number(out, *id);
    } else {
        items.insert(name, items.len() as u64 + 1);
        out.push(0);
        string(out, name);
    }
}

pub(super) fn encode(version: usize, key: &str, value: &Value) -> Option<Vec<u8>> {
    let full = value.get("orders").is_some();
    let orders = value[if full { "orders" } else { "changes" }].as_array()?;
    let trades = value[if full { "history" } else { "trades" }].as_array()?;
    let mut out = vec![u8::from(full)];
    number(&mut out, version as u64);
    string(&mut out, key);
    let mut items = HashMap::new();
    number(&mut out, orders.len() as u64);
    for o in orders {
        if !full && o.as_array()?.len() == 1 {
            out.push(0);
            number(&mut out, o[0].as_u64()?);
            continue;
        }
        let (id, name, buy, price, units, npc) = if full {
            (
                &o["id"],
                &o["item"],
                &o["buy"],
                &o["price"],
                &o["units"],
                &o["npc"],
            )
        } else {
            (&o[0], &o[1], &o[2], &o[3], &o[4], &o[5])
        };
        out.push(1 | (u8::from(buy.as_bool()?) << 1) | (u8::from(npc.as_bool()?) << 2));
        number(&mut out, id.as_u64()?);
        item(&mut out, &mut items, name.as_str()?);
        number(&mut out, price.as_u64()?);
        number(&mut out, units.as_u64()?);
    }
    number(&mut out, trades.len() as u64);
    for t in trades {
        let (at, name, price, units) = if full {
            (&t["at"], &t["item"], &t["price"], &t["units"])
        } else {
            (&t[0], &t[1], &t[2], &t[3])
        };
        number(&mut out, at.as_u64()?);
        item(&mut out, &mut items, name.as_str()?);
        number(&mut out, price.as_u64()?);
        number(&mut out, units.as_u64()?);
    }
    Some(out)
}
