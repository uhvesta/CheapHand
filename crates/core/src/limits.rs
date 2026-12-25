//! When a conversation is summarized: a limit for all models, and rules for some of them.

use std::str::FromStr;

use thiserror::Error;

use crate::glob::fits;

/// Above this share of a model's context there may be no room left to write the summary, so a
/// limit up there counts as none.
const MOST_PERCENT: u64 = 95;
/// Where the runtime begins to summarize by itself.
const RUNTIME_PERCENT: u64 = 80;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LimitError {
    #[error("{0:?} is no limit; write a share such as 60%, or tokens such as 400k")]
    Limit(String),
    #[error("a share has to be from 10% to 95%, and {0} isn't")]
    Share(String),
    #[error("a limit under 10k tokens would leave no room to work")]
    Tokens,
    #[error("{0:?} is no rule; write one like '>800k: 500k' or 'MODEL*: 60%'")]
    Rule(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Limit {
    /// The runtime's own.
    Default,
    Share(u64),
    Tokens(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum When {
    /// The model holds more tokens than this, or fewer.
    Over(u64),
    Under(u64),
    /// Its name fits.
    Named(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompactRules {
    rules: Vec<(When, Limit)>,
    rest: Option<Limit>,
}

/// `800k`, `1.5M`, `200_000` or `200000`.
fn tokens(s: &str) -> Option<u64> {
    let t = s.trim().replace(['_', ','], "").to_lowercase();
    let (n, unit) = match t.strip_suffix('k') {
        Some(n) => (n, 1_000.0),
        None => t
            .strip_suffix('m')
            .map_or((t.as_str(), 1.0), |n| (n, 1_000_000.0)),
    };
    let n: f64 = n.trim().parse().ok()?;
    (n.is_finite() && n > 0.0 && n * unit < 1e12).then_some((n * unit).round() as u64)
}

impl FromStr for Limit {
    type Err = LimitError;

    fn from_str(s: &str) -> Result<Self, LimitError> {
        let t = s.trim();
        if t == "default" {
            return Ok(Self::Default);
        }
        if let Some(p) = t.strip_suffix('%') {
            let share = p
                .trim()
                .parse::<u64>()
                .map_err(|_| LimitError::Limit(t.to_owned()))?;
            return if (10..=MOST_PERCENT).contains(&share) {
                Ok(Self::Share(share))
            } else {
                Err(LimitError::Share(t.to_owned()))
            };
        }
        match tokens(t) {
            Some(n) if n >= 10_000 => Ok(Self::Tokens(n)),
            Some(_) => Err(LimitError::Tokens),
            None => Err(LimitError::Limit(t.to_owned())),
        }
    }
}

impl CompactRules {
    /// Reads the settings `compact_at` and `compact_rules`.
    pub fn read(at: &str, rules: &[String]) -> Result<Self, LimitError> {
        let rest = if at.trim().is_empty() {
            None
        } else {
            Some(at.parse()?)
        };
        let one = |r: &String| {
            let bad = || LimitError::Rule(r.clone());
            let (when, limit) = r.rsplit_once(':').ok_or_else(bad)?;
            let when = when.trim();
            let when = match when.as_bytes().first() {
                Some(b'>') => When::Over(tokens(&when[1..]).ok_or_else(bad)?),
                Some(b'<') => When::Under(tokens(&when[1..]).ok_or_else(bad)?),
                Some(_) => When::Named(when.to_owned()),
                None => return Err(bad()),
            };
            Ok((when, limit.parse()?))
        };
        Ok(Self {
            rules: rules.iter().map(one).collect::<Result<_, LimitError>>()?,
            rest,
        })
    }

    pub fn is_default(&self) -> bool {
        self.rules.is_empty() && self.rest.is_none()
    }

    /// At how many tokens a conversation with this model is summarized, or `None` where that is
    /// left to the runtime. `window` is what the model holds, 0 while it isn't known.
    pub fn threshold(&self, model: &str, window: u64) -> Option<u64> {
        if window == 0 {
            return None;
        }
        let rule = self.rules.iter().find(|(when, _)| match when {
            When::Over(n) => window > *n,
            When::Under(n) => window < *n,
            When::Named(p) => fits(p, model),
        });
        let at = match rule.map(|r| r.1).or(self.rest)? {
            Limit::Default => return None,
            Limit::Share(p) => window * p / 100,
            Limit::Tokens(n) => n,
        };
        (at <= window * MOST_PERCENT / 100).then_some(at)
    }

    /// Where the runtime summarizes when nobody tells it otherwise.
    pub fn runtime_threshold(window: u64) -> u64 {
        window * RUNTIME_PERCENT / 100
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(at: &str, list: &[&str]) -> CompactRules {
        CompactRules::read(
            at,
            &list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
        )
        .unwrap()
    }

    #[test]
    fn without_settings_every_model_keeps_the_runtimes_limit() {
        let r = CompactRules::read("", &[]).unwrap();
        assert!(r.is_default());
        assert_eq!(r.threshold("any", 1_000_000), None);
    }

    #[test]
    fn a_limit_is_a_share_or_tokens() {
        assert_eq!(rules("60%", &[]).threshold("m", 200_000), Some(120_000));
        assert_eq!(rules("400k", &[]).threshold("m", 1_000_000), Some(400_000));
        assert_eq!(rules("0.4M", &[]).threshold("m", 1_000_000), Some(400_000));
        assert_eq!(
            rules("400_000", &[]).threshold("m", 1_000_000),
            Some(400_000)
        );
    }

    #[test]
    fn a_rule_goes_by_the_size_or_the_name_and_the_first_wins() {
        let r = rules("70%", &["fast-*: default", ">800k: 500k", "<64k: 50%"]);
        assert_eq!(r.threshold("fast-1", 1_000_000), None);
        assert_eq!(r.threshold("big", 1_000_000), Some(500_000));
        // Right at the cutoff isn't over it.
        assert_eq!(r.threshold("big", 800_000), Some(560_000));
        assert_eq!(r.threshold("big", 800_001), Some(500_000));
        assert_eq!(r.threshold("tiny", 32_000), Some(16_000));
    }

    #[test]
    fn a_limit_that_the_model_cant_reach_is_none() {
        assert_eq!(rules("400k", &[]).threshold("m", 200_000), None);
        assert_eq!(rules("190k", &[]).threshold("m", 200_000), Some(190_000));
        assert_eq!(rules("190001", &[]).threshold("m", 200_000), None);
        assert_eq!(rules("50%", &[]).threshold("m", 0), None);
    }

    #[test]
    fn nonsense_is_refused_with_an_example() {
        for (at, rule) in [
            ("5%", ""),
            ("99%", ""),
            ("many", ""),
            ("500", ""),
            ("", ">x: 5k"),
            ("", "just words"),
            ("", ": 50%"),
        ] {
            let list = if rule.is_empty() {
                vec![]
            } else {
                vec![rule.to_owned()]
            };
            assert!(CompactRules::read(at, &list).is_err(), "{at} {rule}");
        }
    }
}
