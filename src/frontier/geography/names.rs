use super::*;

#[derive(Clone, Copy)]
enum Tradition {
    Earth,
    Stage,
    Chinese,
    Survey,
    Remnant,
    Colony,
}

impl Tradition {
    fn pick(roll: u64) -> Self {
        match roll % 20 {
            0..=7 => Self::Earth,
            8..=9 => Self::Stage,
            10..=11 => Self::Chinese,
            12..=14 => Self::Survey,
            15..=17 => Self::Remnant,
            _ => Self::Colony,
        }
    }
}

// Rotate the second word each time through the first list. Large custom
// galaxies keep a registry number after exhausting a tradition's vocabulary.
fn pair(left: &[String], right: &[String], n: usize) -> String {
    let i = n % left.len();
    let round = n / left.len();
    let j = (i + round) % right.len();
    let mut name = format!("{} {}", left[i], right[j]);
    let series = round / right.len();
    if series > 0 {
        name.push_str(&format!("-{}", series + 1));
    }
    name
}

impl Geography {
    fn generate(&self, tradition: Tradition, n: usize) -> String {
        use Tradition::*;
        match tradition {
            Survey => format!(
                "{}-{}",
                self.survey[n % self.survey.len()],
                1 + n / self.survey.len()
            ),
            Remnant => pair(&self.remnants, &self.relics, n),
            Colony => pair(&self.settlements, &self.settlers, n),
            Earth | Stage | Chinese => {
                let roots = match tradition {
                    Stage => &self.shakespeare,
                    Chinese => &self.china,
                    _ => &self.roots,
                };
                if n < roots.len() {
                    roots[n].clone()
                } else {
                    pair(roots, &self.suffixes, n - roots.len())
                }
            }
        }
    }
}

impl Rules {
    pub(in crate::frontier) fn chart_names(&self, lanes: &[Vec<u32>]) -> Vec<String> {
        // Settlement waves follow jump lanes. Later arrivals occasionally
        // rename one system without changing its neighbors.
        let mut queue = std::collections::VecDeque::new();
        let mut origins = vec![None; lanes.len()];
        for (i, origin) in origins.iter_mut().enumerate() {
            let roll = self.hash(i as u32 ^ 0xa000_0000);
            if i == 0 || roll.is_multiple_of(12) {
                *origin = Some(Tradition::pick(roll >> 16));
                queue.push_back(i);
            }
        }
        while let Some(i) = queue.pop_front() {
            for &next in &lanes[i] {
                let j = next as usize;
                if origins[j].is_none() {
                    origins[j] = origins[i];
                    queue.push_back(j);
                }
            }
        }
        // Deal the short names across the whole chart, independent of core IDs.
        let mut order: Vec<_> = (0..self.systems).collect();
        for i in (1..order.len()).rev() {
            let j = self.hash(i as u32 ^ 0xc000_0000) % (i as u64 + 1);
            order.swap(i, j as usize);
        }
        let mut names = vec![String::new(); lanes.len()];
        let mut counts = [0; 6];
        for s in order {
            let i = s as usize;
            if let Some(name) = self.geography.named.get(&s) {
                names[i] = name.clone();
                continue;
            }
            let roll = self.hash(s ^ 0xb000_0000);
            let style = if roll.is_multiple_of(5) {
                Tradition::pick(roll >> 16)
            } else {
                origins[i].expect("connected galaxy")
            };
            let n = &mut counts[style as usize];
            names[i] = self.geography.generate(style, *n);
            *n += 1;
        }
        names
    }
}
