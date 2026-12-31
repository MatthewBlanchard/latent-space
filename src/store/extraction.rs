//! Reuse stable fields across consecutive extractions. A transaction boundary,
//! intervening result or different timestamp invalidates both cached views.
use super::*;

#[derive(Default)]
pub(super) struct Cycle {
    last: Option<(i64, u64, usize)>,
    public: Option<Value>,
    private: Vec<u8>,
}

impl Cycle {
    // A gather changes only its own pilot. No other action can run between
    // adjacent cursors, so a different previous pilot is safe to compare.
    pub fn begin(&mut self, world: &World, cursor: i64, id: usize) -> bool {
        let previous = self.last.replace((cursor, world.now, id));
        let Some((_, _, other)) = previous.filter(|(n, t, _)| *n == cursor - 1 && *t == world.now)
        else {
            self.public = None;
            return false;
        };
        let p = &world.pilots[id];
        let q = &world.pilots[other];
        id != other
            && p.record == q.record
            && p.pending() == q.pending()
            && p.queue.front() == q.queue.front()
    }

    // For an unsurveyed starter field only the remaining stock varies. A
    // surveyed pilot also draws from that stock, but has a private discovery.
    pub fn observation(
        &mut self,
        world: &World,
        receipt: &crate::Receipt,
        event: &mut wire::Record,
    ) {
        let p = &world.pilots[receipt.pilot].record;
        if let Some(view) = &mut self.public {
            for key in receipt.moved.keys() {
                view["remaining"][key] = Value::from(world.field[key]);
            }
        }
        if world.surveyed(p.org, 0) {
            event.field("observation", &world.observation(0, p.org));
        } else {
            let view = self
                .public
                .get_or_insert_with(|| world.observation(0, p.org));
            event.field("observation", view);
        }
    }

    pub fn state(
        &mut self,
        reuse: bool,
        event: &mut wire::Record,
        view: &PilotView<'_>,
    ) -> Result<&[u8]> {
        if reuse {
            event.encoded("pilot_state", &self.private);
        } else {
            self.private.clear();
            self.private
                .extend_from_slice(event.typed("pilot_state", view)?);
        }
        Ok(&self.private)
    }
}
