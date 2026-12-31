use super::*;

const DAY: u64 = 86_400_000;
const MILESTONES: [(u32, u64); 12] = [
    (0, 0),
    (10, 30),
    (20, 180),
    (30, 720),
    (40, 2880),
    (50, 7200),
    (60, 17280),
    (70, 43200),
    (80, 108000),
    (90, 259200),
    (95, 525600),
    (99, 1051200),
];
fn threshold(level: u32) -> u64 {
    for pair in MILESTONES.windows(2) {
        let [(a, start), (b, end)] = [pair[0], pair[1]];
        if level <= b {
            return 60_000 * (start + (end - start) * u64::from(level - a) / u64::from(b - a));
        }
    }
    u64::MAX
}

#[derive(PartialEq, Eq, Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Practice {
    work_ms: u64,
    // A virtual practice date retains the unrecovered portion of rust.
    practiced_ms: u64,
}
fn decay_cap(level: u32) -> u32 {
    level.saturating_sub(50).div_ceil(10).min(5)
}
impl Practice {
    fn penalty(&self, mastery: u32, now: u64) -> u32 {
        let cap = decay_cap(mastery);
        let inactive = now
            .saturating_sub(self.practiced_ms + 7 * DAY)
            .min(90 * DAY);
        (inactive * u64::from(cap) / (90 * DAY)) as u32
    }
}
impl PilotRecord {
    pub(crate) fn skill_status(&self, now: u64) -> Option<Value> {
        let p = self.profile.as_ref()?;
        // Protected skills already have their exact effective level in
        // profile.skills. Avoid copying them into every receipt and replay.
        if !p.skills.values().any(|level| *level > 50) {
            return None;
        }
        let mut out = json!({});
        for (k, v) in &p.practice {
            let earned = self.level(k);
            if earned <= 50 {
                continue;
            }
            let loss = v.penalty(earned, now);
            let cap = decay_cap(earned);
            let next = (loss < cap).then(|| {
                v.practiced_ms + 7 * DAY + (90 * DAY * u64::from(loss + 1)).div_ceil(u64::from(cap))
            });
            let remaining = (earned < 99).then(|| threshold(earned + 1).saturating_sub(v.work_ms));
            out[k] = json!({"mastery":earned,"effective":earned-loss,"next_decay_ms":next,"work_to_level_ms":remaining});
        }
        Some(out)
    }
    pub(crate) fn effective(&self, key: &str, now: u64) -> u32 {
        let mastery = self.level(key);
        let loss = self
            .profile
            .as_ref()
            .and_then(|p| p.practice.get(key))
            .map_or(0, |v| v.penalty(mastery, now));
        mastery.saturating_sub(loss)
    }
    pub(crate) fn proficiency(&self, parent: &str, specialty: &str, now: u64) -> u32 {
        (self.effective(parent, now) + 3 * self.effective(specialty, now)) / 4
    }
    pub(crate) fn work(
        &mut self,
        now: u64,
        parent: &str,
        specialty: &str,
        difficulty: u32,
        ms: u64,
    ) {
        if ms == 0 {
            return;
        }
        let profile = self.profile_mut();
        for (name, effort) in [(parent, ms / 2), (specialty, ms)] {
            let mastery = profile.skills.entry(name.into()).or_default();
            let practice = profile
                .practice
                .entry(name.into())
                .or_insert_with(|| Practice {
                    work_ms: threshold(*mastery),
                    practiced_ms: now,
                });
            let gain = match (*mastery as i64) - (difficulty as i64) {
                31.. => 5,
                11..=30 => 40,
                -10..=10 => 100,
                -25..=-11 => 125,
                _ => 50,
            };
            let idle = now.saturating_sub(practice.practiced_ms).min(97 * DAY);
            let remaining = if practice.penalty(*mastery, now) == 0 {
                0
            } else {
                idle.saturating_sub(effort * 20)
            };
            practice.practiced_ms = now - remaining;
            practice.work_ms = (practice.work_ms + effort * gain / 100).min(threshold(99));
            while *mastery < 99 && practice.work_ms >= threshold(*mastery + 1) {
                *mastery += 1;
            }
        }
    }
    pub(crate) fn wear_by_use(&mut self) {
        let p = self.profile_mut();
        p.wear = (p.wear + 1).min(100);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn perfect_proficiency_requires_both_skills() {
        let mut pilot = Pilot::new(0);
        let p = &mut pilot.record;
        p.profile_mut().skills.insert("industry".into(), 99);
        assert_eq!(p.proficiency("industry", "assembly", 0), 24);
        p.profile_mut().skills.insert("assembly".into(), 98);
        assert_eq!(p.proficiency("industry", "assembly", 0), 98);
        p.profile_mut().skills.insert("assembly".into(), 99);
        assert_eq!(p.proficiency("industry", "assembly", 0), 99);
        p.profile_mut().skills.insert("industry".into(), 98);
        assert_eq!(p.proficiency("industry", "assembly", 0), 98);
    }

    #[test]
    fn rust_never_erases_mastery_and_a_token_action_cannot_reset_it() {
        let mut pilot = Pilot::new(0);
        let p = &mut pilot.record;
        p.profile_mut().skills.insert("mining".into(), 99);
        p.work(0, "mining", "metals", 30, 10_000);
        assert_eq!(p.effective("mining", 7 * DAY), 99);
        let status = p.skill_status(0).unwrap();
        assert_eq!(status["mining"]["next_decay_ms"], 25 * DAY);
        assert!(status.get("metals").is_none());
        assert_eq!(p.effective("mining", 100 * DAY), 94);
        p.work(100 * DAY, "mining", "metals", 30, 10_000);
        assert!(p.effective("mining", 100 * DAY) < 99);
        assert_eq!(p.level("mining"), 99);
        assert_eq!(p.level("metals"), 0);
        for _ in 0..12 {
            p.work(100 * DAY, "mining", "metals", 10, DAY);
        }
        assert_eq!(p.effective("mining", 100 * DAY), 99);
        assert!(p.level("metals") > 30);
        assert_eq!(p.effective("metals", 300 * DAY), p.level("metals"));
    }
}
