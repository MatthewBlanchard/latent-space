// Most private station accounts have only a few stacks. Keep their keys
// sorted so the save and wire encodings stay identical to Stock.
use super::*;

#[derive(Clone, Default, Deserialize)]
#[serde(from = "Stock")]
pub(super) struct Holdings(Vec<(String, u32)>);

impl From<Stock> for Holdings {
    fn from(stock: Stock) -> Self {
        let mut rows = Vec::with_capacity(stock.len());
        rows.extend(stock);
        Self(rows)
    }
}

impl Serialize for Holdings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(k, v)| (k, v)))
    }
}

impl Holdings {
    fn find(&self, item: &str) -> Result<usize, usize> {
        self.0.binary_search_by(|(k, _)| k.as_str().cmp(item))
    }
    pub(super) fn get(&self, item: &str) -> Option<&u32> {
        self.find(item).ok().map(|i| &self.0[i].1)
    }
    pub(super) fn balance(&mut self, item: &str) -> &mut u32 {
        let i = self.find(item).unwrap_or_else(|i| {
            self.0.insert(i, (item.to_owned(), 0));
            i
        });
        &mut self.0[i].1
    }
    pub(super) fn insert(&mut self, item: String, units: u32) {
        match self.find(&item) {
            Ok(i) => self.0[i].1 = units,
            Err(i) => self.0.insert(i, (item, units)),
        }
    }
    pub(super) fn take(&mut self, item: &str, units: u32) -> Result<(), Failure> {
        let i = self.find(item);
        let available = i.map_or(0, |j| self.0[j].1);
        if available < units {
            return Err(Failure::InsufficientStock {
                item: item.into(),
                available,
            });
        }
        if let Ok(i) = i {
            if available == units {
                self.0.remove(i);
                if self.0.is_empty() {
                    self.0 = Vec::new();
                }
            } else {
                self.0[i].1 -= units;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl std::ops::Index<&str> for Holdings {
    type Output = u32;
    fn index(&self, key: &str) -> &u32 {
        self.get(key).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holdings_match_stock_after_edits_and_round_trips() -> anyhow::Result<()> {
        let mut stock = Stock::new();
        let mut goods = Holdings::default();
        for i in (0..40).rev() {
            let item = format!("item-{i}");
            *goods.balance(&item) += i + 1;
            stock.insert(item, i + 1);
        }
        goods.insert("item-9".into(), u32::MAX);
        stock.insert("item-9".into(), u32::MAX);
        for item in ["missing", "item-0", "item-1", "item-9", "item-39"] {
            for units in [2, 1, 0, 37] {
                assert_eq!(goods.take(item, units), take(&mut stock, item, units));
                let bytes = crate::wire::encode_typed(&goods)?;
                assert_eq!(bytes, crate::wire::encode_typed(&stock)?);
                assert_eq!(json!(goods), json!(stock));
                goods = serde_json::from_value(crate::wire::decode(&bytes)?)?;
                assert_eq!(goods.get(item), stock.get(item));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod snapshots {
    use super::*;

    #[test]
    fn restore_keeps_order_ownership_book_order_and_workshop_state() -> anyhow::Result<()> {
        let mut book = Exchange::default();
        for id in [1, 4, 9] {
            let a = book.accounts.entry(id).or_default();
            a.credits = u64::MAX - id as u64;
            a.ready_ms = 11;
            a.goods.insert("plate".into(), u32::MAX);
        }
        for (id, owner) in [(5, Some(4)), (7, None), (9, Some(1)), (3, Some(4))] {
            book.orders.push(Order {
                id,
                owner,
                civic: false,
                item: "ore".into(),
                price: 20,
                units: 3,
                buy: true,
            });
        }
        book.lines.insert(
            4,
            serde_json::from_value(json!({
                "kind":"forge","rent":null,"level":1,"wear":4,"ready":100,"policy":null
            }))?,
        );
        let mut seen = vec![];
        book.restore_accounts(|id, body| {
            let mut expected = json!(book.accounts[&id]);
            expected["orders"] = match id {
                1 => json!([9]),
                4 => json!([5, 3]),
                _ => json!([]),
            };
            if id == 4 {
                expected["line"] = json!(book.lines[&id]);
            }
            // The typed line uses declaration order, whereas JSON sorts keys.
            let packet = [&[crate::wire::PACKET][..], body.as_ref()].concat();
            assert_eq!(crate::wire::decode(&packet).unwrap(), expected);
            assert_eq!(packet.len(), crate::wire::encode(&expected).len());
            seen.push(id);
        })?;
        assert_eq!(seen, [1, 4, 9]);
        Ok(())
    }
}
